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
        const val INSTALLED = "Installed."
        const val UPDATED_SELF = "Iris App Store updated."
        const val CHANGED = "to.iris.hapstore.INSTALL_CHANGED"
        private const val CHANGED_INSTALL = "The installed app changed. Review the update again."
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

    private fun bindingFor(info: PackageInfo): JSONObject? {
        val raw = prefs.getString("publisher/${info.packageName}", null) ?: return null
        return JSONObject(raw).takeIf { it.getLong("firstInstall") == info.firstInstallTime }
    }

    private fun deviceApp(info: PackageInfo): DeviceApp {
        val identity = info.identity()
        val binding = bindingFor(info)
        val isSelf = info.packageName == app.packageName
        val publisher = if (isSelf && BuildConfig.SELF_PUBLISHER.isNotEmpty()) {
            BuildConfig.SELF_PUBLISHER
        } else {
            binding?.takeIf { identity.continues(it.getJSONArray("certificates").strings()) }
                ?.getString("publisher")
        }
        val source = runCatching { pm.getInstallSourceInfo(info.packageName) }.getOrNull()
        val label = info.applicationInfo?.loadLabel(pm)?.toString()?.trim().orEmpty()
        return DeviceApp(info.packageName, label.takeUnless { it.isBlank() || it == info.packageName } ?: "Unnamed app",
            info.versionName ?: info.longVersionCode.toString(), info.longVersionCode,
            publisher, !isSelf && !isSystem(info), identity.certificates,
            source?.installingPackageName, info.firstInstallTime, info.lastUpdateTime)
    }

    /** Android provides every inventory row. A publisher binding follows this installation's signer lineage. */
    fun installed(): List<DeviceApp> {
        recover()
        return pm.getInstalledPackages(PackageManager.GET_SIGNING_CERTIFICATES)
            .filterNot(::isSystem).map(::deviceApp).sortedWith(compareBy({ it.label.lowercase() }, { it.packageId }))
    }

    private fun eligible(release: ApkRelease, info: PackageInfo?, device: DeviceApp?, consent: Boolean): String? {
        selfUpdateBlockReason(release.packageId, app.packageName, BuildConfig.SELF_PUBLISHER, release.publisher)?.let { return it }
        if (info == null || device == null) return null
        if (isSystem(info)) return "Android manages this system app."
        // A damaged or unrecognised lineage must never turn an existing binding into an adoption offer.
        if (device.publisher == null && bindingFor(info) != null) return "This update has a different app signer."
        val publisher = device.publisher ?: release.publisher
        if (CatalogNative.validateUpgrade(publisher, device.versionCode, release.publisher, release.versionCode) != null)
            return if (publisher != release.publisher) "This update belongs to a different publisher."
                else "This app is already at this version or newer."
        return device.adoptionProblem(release, consent)
    }

    fun blockReason(release: ApkRelease): String? {
        val info = packageInfo(release.packageId)
        return eligible(release, info, info?.let(::deviceApp), consent = true)
    }

    fun blockReason(release: ApkRelease, reviewed: DeviceApp?): String? =
        checkReview(release, reviewed, consent = true)

    private fun checkReview(release: ApkRelease, reviewed: DeviceApp?, consent: Boolean): String? {
        val info = packageInfo(release.packageId)
        val current = info?.let(::deviceApp)
        if ((current == null) != (reviewed == null) ||
            (current != null && reviewed != null && !current.sameInstallation(reviewed))) return CHANGED_INSTALL
        return eligible(release, info, current, consent)
    }

    fun uninstallIntent(packageId: String): Intent {
        val info = requireNotNull(packageInfo(packageId)) { "This app is no longer installed." }
        require(packageId != app.packageName && !isSystem(info)) { "This app cannot be removed here." }
        return Intent(Intent.ACTION_DELETE, Uri.fromParts("package", packageId, null))
            .putExtra(Intent.EXTRA_RETURN_RESULT, true)
    }

    fun status(): String? = prefs.getString("notice", null)

    fun dismissStatus(message: String) = synchronized(lock) {
        if (status() == message) prefs.edit().remove("notice").apply()
    }

    fun pendingPackage(): String? = synchronized(lock) {
        pending()?.getString("package") ?: transfer?.release?.packageId
    }

    /** Only the foreground activity presents the system-supplied confirmation. */
    fun takeConfirmation(): Intent? = synchronized(lock) {
        val intent = confirmation ?: return@synchronized null
        confirmation = null
        val operation = pending() ?: return@synchronized null
        if (operation.has("review") && stamp(packageInfo(operation.getString("package"))?.let(::deviceApp)) != operation.getString("review")) {
            runCatching { installer.abandonSession(operation.getInt("session")) }
            finish(CHANGED_INSTALL)
            return@synchronized null
        }
        intent
    }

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
            if (!operation.optBoolean("adoption") && acceptInstalled(operation, checkFile = true)) return
            finish("Install cancelled.")
        }
    }

    /** Run on a worker. Completion of this call only means the session was submitted to Android. */
    fun install(release: ApkRelease, reviewed: DeviceApp?, adoptExternal: Boolean = false) {
        recover()
        val job = ApkDownload(release)
        synchronized(lock) {
            check(pending() == null && transfer == null) { "Finish or cancel the pending install first." }
            check(pm.canRequestPackageInstalls()) { "Allow Iris App Store to install apps in Android settings." }
            checkReview(release, reviewed, adoptExternal)?.let { throw InstallProblem(it) }
            check(prefs.edit().putBoolean("downloading", true)
                .putString("notice", "Downloading…").commit()) {
                "Could not save the pending download."
            }
            transfer = job
        }
        changed()
        val file = File(app.cacheDir, "hapstore-install.apk")
        try {
            job.writeTo(file)
            val apk = pm.getPackageArchiveInfo(file.absolutePath, PackageManager.GET_SIGNING_CERTIFICATES)
                ?: throw InstallProblem("Android could not read the downloaded app.")
            val previous = reviewed?.let { ApkIdentity(it.packageId, it.versionCode, it.certificates, emptySet()) }
            apk.identity().verify(release, previous)
            job.checkActive()
            stage(file, job, reviewed, adoptExternal)
        } catch (e: Exception) {
            val message = runCatching { job.checkActive() }.exceptionOrNull()?.message
                ?: (e as? InstallProblem)?.message ?: "The app could not be installed. Please try again."
            prefs.edit().remove("downloading").putString("notice", message).apply()
            throw IllegalStateException(message, e)
        } finally {
            file.delete()
            synchronized(lock) { if (transfer === job) transfer = null }
            changed()
        }
    }

    private fun stage(file: File, job: ApkDownload, reviewed: DeviceApp?, adoptExternal: Boolean) {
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
                    checkReview(release, reviewed, adoptExternal)?.let { throw InstallProblem(it) }
                    val operation = JSONObject().apply {
                        put("session", id)
                        put("review", stamp(reviewed))
                        reviewed?.let { put("firstInstall", it.firstInstallTime) }
                        put("adoption", reviewed != null && reviewed.publisher == null && adoptExternal)
                        put("package", release.packageId)
                        put("publisher", release.publisher)
                        put("version", release.versionCode)
                        put("hash", release.sha256)
                        put("certificates", JSONArray(release.certificates))
                    }
                    check(prefs.edit().remove("downloading").putString("pending", operation.toString())
                        .putString("notice", "Waiting for Android confirmation.").commit()) {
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

    // Stable across process death. Display labels and version names are not installation identity.
    private fun stamp(device: DeviceApp?): String {
        if (device == null) return "absent"
        return JSONArray().put(device.packageId).put(device.versionCode).put(device.firstInstallTime)
            .put(device.lastUpdateTime).put(device.publisher ?: JSONObject.NULL)
            .put(device.installerPackage ?: JSONObject.NULL).put(JSONArray(device.certificates.sorted())).toString()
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
            if (installer.getSessionInfo(id) == null && !operation.optBoolean("adoption")) {
                if (!acceptInstalled(operation, checkFile = true)) finish("Install interrupted. You can try again.")
            } else if (confirmation == null) {
                // Only Android's terminal success callback can adopt an external app.
                // Keep its journal if the UI restarts ahead of the manifest receiver.
                val message = "Waiting for Android. If the dialog was closed, cancel this request and try again."
                if (status() != message) {
                    prefs.edit().putString("notice", message).apply()
                    changed()
                }
            }
        }
    }

    private fun acceptInstalled(operation: JSONObject, checkFile: Boolean): Boolean {
        val packageId = operation.getString("package")
        val isSelf = packageId == app.packageName
        val info = packageInfo(packageId) ?: return false
        if (operation.has("firstInstall") && operation.getLong("firstInstall") != info.firstInstallTime) return false
        val existing = bindingFor(info)
        if (existing != null && existing.getString("publisher") != operation.getString("publisher")) return false
        if (info.longVersionCode != operation.getLong("version") ||
            info.identity().certificates != operation.getJSONArray("certificates").strings() ||
            (checkFile && !isSelf && runCatching { pm.getInstallSourceInfo(packageId).installingPackageName }.getOrNull() != app.packageName))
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
        finish(if (isSelf) UPDATED_SELF else INSTALLED, packageId, binding)
        return true
    }

    private fun finish(message: String, packageId: String? = null, binding: JSONObject? = null) {
        val editor = prefs.edit().remove("pending").remove("downloading").putString("notice", message)
        if (binding != null) editor.putString("publisher/$packageId", binding.toString())
        check(editor.commit()) { "Could not save the installer result." }
        processSession = null
        confirmation = null
        changed()
    }

    internal fun onSelfReplaced() {
        recover()
    }

    internal fun onStatus(intent: Intent) = synchronized(lock) {
        val operation = pending() ?: return@synchronized
        val id = intent.data?.schemeSpecificPart?.toIntOrNull() ?: return@synchronized
        if (operation.getInt("session") != id || intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, id) != id)
            return@synchronized
        when (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)) {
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
            PackageInstaller.STATUS_FAILURE_STORAGE -> finish("Free up space to install this app.")
            PackageInstaller.STATUS_FAILURE_INCOMPATIBLE -> finish("This app is incompatible with this device.")
            PackageInstaller.STATUS_FAILURE_CONFLICT -> finish("This app conflicts with the installed version.")
            else -> finish("Android declined the install.")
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

class SelfUpdatedReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_MY_PACKAGE_REPLACED) {
            Packages(context).onSelfReplaced()
        }
    }
}
