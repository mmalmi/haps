package to.iris.hapstore

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInfo
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.MessageDigest

@Suppress("DEPRECATION")
class Packages(context: Context) {
    private val app = context.applicationContext
    private val pm = app.packageManager
    private val installer = pm.packageInstaller
    private val prefs = app.getSharedPreferences("hapstore.install", Context.MODE_PRIVATE)

    companion object {
        const val CHANGED = "to.iris.hapstore.INSTALL_CHANGED"
        private val lock = Any()
        private var transfer: ApkDownload? = null
        private var processSession: Int? = null
        private var confirmation: Intent? = null
    }

    private fun changed() = app.sendBroadcast(Intent(CHANGED).setPackage(app.packageName))

    private fun packageInfo(id: String): PackageInfo? = try {
        pm.getPackageInfo(id, PackageManager.GET_SIGNING_CERTIFICATES)
    } catch (_: PackageManager.NameNotFoundException) {
        null
    }

    private fun isSystem(info: PackageInfo): Boolean =
        info.applicationInfo?.let { it.flags and ApplicationInfo.FLAG_SYSTEM != 0 } ?: true

    private fun publisher(info: PackageInfo): String? {
        val raw = prefs.getString("publisher/${info.packageName}", null) ?: return null
        val binding = JSONObject(raw)
        if (binding.getLong("firstInstall") != info.firstInstallTime) return null
        val current = info.identity()
        if (!current.continues(binding.getJSONArray("certificates").strings())) return null
        val source = runCatching { pm.getInstallSourceInfo(info.packageName) }.getOrNull()
        return binding.getString("publisher").takeIf { source?.installingPackageName == app.packageName }
    }

    /** Android provides every inventory row. Local records bind a publisher to one actual installation. */
    fun installed(): List<DeviceApp> {
        recover()
        return pm.getInstalledPackages(PackageManager.GET_SIGNING_CERTIFICATES)
            .filterNot(::isSystem)
            .map { info ->
                val label = info.applicationInfo?.loadLabel(pm)?.toString().orEmpty()
                DeviceApp(info.packageName, label.ifBlank { info.packageName },
                    info.versionName ?: info.longVersionCode.toString(), info.longVersionCode,
                    publisher(info), info.packageName != app.packageName)
            }.sortedWith(compareBy({ it.label.lowercase() }, { it.packageId }))
    }

    fun blockReason(release: ApkRelease): String? {
        if (release.packageId == app.packageName) return "This store cannot replace itself."
        val info = packageInfo(release.packageId) ?: return null
        if (isSystem(info)) return "Android manages this system app."
        val publisher = publisher(info) ?: return "This installation is managed outside Hapstore."
        return CatalogNative.validateUpgrade(publisher, info.longVersionCode, release.publisher, release.versionCode)
    }

    fun uninstallIntent(packageId: String): Intent {
        val info = requireNotNull(packageInfo(packageId)) { "This app is no longer installed." }
        require(packageId != app.packageName && !isSystem(info)) { "This app cannot be removed here." }
        return Intent(Intent.ACTION_DELETE, Uri.fromParts("package", packageId, null))
            .putExtra(Intent.EXTRA_RETURN_RESULT, true)
    }

    fun status(): String? = prefs.getString("status", null)

    fun dismissStatus(message: String) = synchronized(lock) {
        if (status() == message) prefs.edit().remove("status").apply()
    }

    fun pendingPackage(): String? = synchronized(lock) {
        pending()?.getString("package") ?: transfer?.release?.packageId
    }

    /** Only the foreground activity presents the system-supplied confirmation. */
    fun takeConfirmation(): Intent? = synchronized(lock) { confirmation.also { confirmation = null } }

    fun cancelPending() {
        synchronized(lock) {
            val operation = pending()
            if (operation == null) {
                transfer?.cancel()
                return
            }
            val id = operation.getInt("session")
            if (installer.getSessionInfo(id) != null) {
                installer.abandonSession(id)
                // A sealed session can already be finishing. Its terminal callback is authoritative.
                return
            }
            if (acceptInstalled(operation, checkFile = true)) return
            finish("Install cancelled.")
        }
    }

    /** Run on a worker. Completion of this call only means the session was submitted to Android. */
    fun install(release: ApkRelease) {
        recover()
        val job = ApkDownload(release)
        synchronized(lock) {
            check(pending() == null && transfer == null) { "Finish or cancel the pending install first." }
            check(pm.canRequestPackageInstalls()) { "Allow Hapstore to install apps in Android settings." }
            blockReason(release)?.let { error(it) }
            check(prefs.edit().putBoolean("downloading", true)
                .putString("status", "Downloading ${release.packageId}…").commit()) {
                "Could not save the pending download."
            }
            transfer = job
        }
        changed()
        val file = File(app.cacheDir, "hapstore-install.apk")
        try {
            val initial = packageInfo(release.packageId)
            job.writeTo(file)
            val apk = pm.getPackageArchiveInfo(file.absolutePath, PackageManager.GET_SIGNING_CERTIFICATES)
                ?: error("Android could not read this APK.")
            apk.identity().verify(release, initial?.identity())
            job.checkActive()
            stage(file, job, initial)
        } catch (e: Exception) {
            val message = runCatching { job.checkActive() }.exceptionOrNull()?.message
                ?: e.message ?: "Installation failed."
            prefs.edit().remove("downloading").putString("status", message).apply()
            throw IllegalStateException(message, e)
        } finally {
            file.delete()
            synchronized(lock) { if (transfer === job) transfer = null }
            changed()
        }
    }

    private fun stage(file: File, job: ApkDownload, initial: PackageInfo?) {
        val release = job.release
        val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
            setAppPackageName(release.packageId)
            setSize(file.length())
            setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_REQUIRED)
            setInstallReason(PackageManager.INSTALL_REASON_USER)
            if (Build.VERSION.SDK_INT >= 33) setPackageSource(PackageInstaller.PACKAGE_SOURCE_STORE)
        }
        val id = installer.createSession(params)
        try {
            installer.openSession(id).use { session ->
                session.openWrite("base.apk", 0, file.length()).use { output ->
                    file.inputStream().use { input -> input.copyTo(output, 64 * 1024) }
                    session.fsync(output)
                }
                synchronized(lock) {
                    job.checkActive()
                    val current = packageInfo(release.packageId)
                    check(current?.lastUpdateTime == initial?.lastUpdateTime &&
                        current?.firstInstallTime == initial?.firstInstallTime &&
                        current?.longVersionCode == initial?.longVersionCode) {
                        "Installed app changed during download. Refresh and retry."
                    }
                    blockReason(release)?.let { error(it) }
                    val operation = JSONObject().apply {
                        put("session", id)
                        put("package", release.packageId)
                        put("publisher", release.publisher)
                        put("version", release.versionCode)
                        put("hash", release.sha256)
                        put("certificates", JSONArray(release.certificates))
                    }
                    check(prefs.edit().remove("downloading").putString("pending", operation.toString())
                        .putString("status", "Waiting for Android confirmation.").commit()) {
                        "Could not save the pending installation."
                    }
                    processSession = id
                    val intent = Intent(app, InstallStatusReceiver::class.java)
                        .setData(Uri.fromParts("hapstore-session", id.toString(), null))
                    val result = PendingIntent.getBroadcast(app, id, intent,
                        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                    session.commit(result.intentSender)
                }
            }
        } catch (e: Exception) {
            runCatching { installer.abandonSession(id) }
            synchronized(lock) {
                if (pending()?.optInt("session") == id) finish("Installation failed.")
            }
            throw e
        }
    }

    private fun pending(): JSONObject? = prefs.getString("pending", null)?.let(::JSONObject)

    /** Called on a worker. A missed result can bind a publisher only to those exact APK bytes. */
    private fun recover() = synchronized(lock) {
        if (transfer != null) return@synchronized
        File(app.cacheDir, "hapstore-install.apk").takeIf { it.exists() }?.delete()
        val operation = pending()
        val id = operation?.getInt("session")
        // A killed staging worker can leave an uncommitted session without a callback.
        installer.mySessions.filter { it.sessionId != id && !it.isCommitted }.forEach {
            runCatching { installer.abandonSession(it.sessionId) }
        }
        if (operation == null && prefs.getBoolean("downloading", false)) {
            finish("Download interrupted. You can try again.")
        }
        if (operation != null && id != null && id != processSession) {
            if (installer.getSessionInfo(id) == null) {
                if (!acceptInstalled(operation, checkFile = true)) finish("Install interrupted. You can try again.")
            } else if (confirmation == null) {
                val message = "Install pending in Android. If its dialog was closed, cancel the request and retry."
                if (status() != message) {
                    prefs.edit().putString("status", message).apply()
                    changed()
                }
            }
        }
    }

    private fun acceptInstalled(operation: JSONObject, checkFile: Boolean): Boolean {
        val packageId = operation.getString("package")
        val info = packageInfo(packageId) ?: return false
        if (info.longVersionCode != operation.getLong("version") ||
            info.identity().certificates != operation.getJSONArray("certificates").strings() ||
            runCatching { pm.getInstallSourceInfo(packageId).installingPackageName }.getOrNull() != app.packageName)
            return false
        if (checkFile) {
            val path = info.applicationInfo?.sourceDir ?: return false
            val digest = MessageDigest.getInstance("SHA-256")
            try {
                File(path).inputStream().use { input ->
                    val buffer = ByteArray(64 * 1024)
                    while (true) {
                        val count = input.read(buffer)
                        if (count < 0) break
                        digest.update(buffer, 0, count)
                    }
                }
            } catch (_: java.io.IOException) {
                return false // Android removed or replaced the APK during recovery.
            }
            if (digest.digest().hexDigest() != operation.getString("hash")) return false
        }
        val binding = JSONObject().apply {
            put("publisher", operation.getString("publisher"))
            put("certificates", operation.getJSONArray("certificates"))
            put("firstInstall", info.firstInstallTime)
        }
        finish("Installed $packageId.", packageId, binding)
        return true
    }

    private fun finish(message: String, packageId: String? = null, binding: JSONObject? = null) {
        val editor = prefs.edit().remove("pending").remove("downloading").putString("status", message)
        if (binding != null) editor.putString("publisher/$packageId", binding.toString())
        check(editor.commit()) { "Could not save the installer result." }
        processSession = null
        confirmation = null
        changed()
    }

    internal fun onStatus(intent: Intent) = synchronized(lock) {
        val operation = pending() ?: return@synchronized
        val id = intent.data?.schemeSpecificPart?.toIntOrNull() ?: return@synchronized
        if (operation.getInt("session") != id || intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, id) != id)
            return@synchronized
        when (val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
            PackageInstaller.STATUS_PENDING_USER_ACTION -> {
                val dialog: Intent? = intent.getParcelableExtra(Intent.EXTRA_INTENT)
                    ?: intent.getParcelableExtra("android.content.pm.extra.INTENT")
                if (dialog == null) {
                    runCatching { installer.abandonSession(id) }
                    finish("Android did not supply a confirmation dialog.")
                } else {
                    confirmation = dialog
                    changed()
                }
            }
            PackageInstaller.STATUS_SUCCESS -> {
                if (!acceptInstalled(operation, checkFile = false)) finish("Android's installed package changed.")
            }
            PackageInstaller.STATUS_FAILURE_ABORTED -> finish("Install cancelled.")
            else -> {
                val detail = intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)?.take(320)
                finish("Android declined the install ($status).${detail?.let { " $it" }.orEmpty()}")
            }
        }
    }
}

private fun PackageInfo.identity(): ApkIdentity {
    val signing = signingInfo
    val current = signing?.apkContentsSigners.orEmpty().mapTo(mutableSetOf()) {
        MessageDigest.getInstance("SHA-256").digest(it.toByteArray()).hexDigest()
    }
    val history = signing?.signingCertificateHistory.orEmpty().mapTo(mutableSetOf()) {
        MessageDigest.getInstance("SHA-256").digest(it.toByteArray()).hexDigest()
    }
    return ApkIdentity(packageName, longVersionCode, current, history)
}

private fun JSONArray.strings() = (0 until length()).mapTo(mutableSetOf()) { getString(it) }

class InstallStatusReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        Packages(context).onStatus(intent)
    }
}
