package to.iris.hapstore

import java.io.File
import java.net.URI
import java.security.MessageDigest
import javax.net.ssl.HttpsURLConnection

/** A release and its APK selected from the verified catalog records. */
data class ApkRelease(
    val packageId: String,
    val publisher: String,
    val version: String,
    val versionCode: Long,
    val sha256: String,
    val certificates: Set<String>,
    val url: String,
    val size: Long? = null,
)

data class DeviceApp(
    val packageId: String,
    val label: String,
    val version: String,
    val versionCode: Long,
    val publisher: String?,
    val canRemove: Boolean,
    val certificates: Set<String>,
    val installerPackage: String?,
    val firstInstallTime: Long,
    val lastUpdateTime: Long,
) {
    internal fun sameInstallation(other: DeviceApp): Boolean =
        packageId == other.packageId && versionCode == other.versionCode &&
            publisher == other.publisher && certificates == other.certificates &&
            installerPackage == other.installerPackage && firstInstallTime == other.firstInstallTime &&
            lastUpdateTime == other.lastUpdateTime

    internal fun adoptionProblem(release: ApkRelease, consent: Boolean): String? {
        if (publisher != null) return null
        if (packageId != release.packageId) return "This release is for a different app."
        // There is no trusted store publisher for this installation yet. The listing must
        // match its actual current signer set before we offer to associate a publisher.
        if (certificates.isEmpty() || certificates != release.certificates)
            return "This update has a different app signer."
        return if (consent) null else "Review this update before choosing a publisher."
    }
}

// Only these messages are suitable for display. Platform and network exceptions can contain paths and URLs.
internal class InstallProblem(message: String) : IllegalArgumentException(message)

internal fun checkInstall(condition: Boolean, message: String) {
    if (!condition) throw InstallProblem(message)
}

internal fun selfUpdateBlockReason(
    packageId: String,
    selfPackage: String,
    selfPublisher: String,
    releasePublisher: String,
): String? {
    if (packageId != selfPackage) return null
    if (selfPublisher.isEmpty()) return "This store cannot replace itself."
    if (releasePublisher != selfPublisher) return "This update belongs to a different publisher."
    return null
}

internal data class ApkIdentity(
    val packageId: String,
    val versionCode: Long,
    val certificates: Set<String>,
    val history: Set<String>,
) {
    // Android permits a single signer to rotate with a verified certificate lineage.
    fun continues(previous: Set<String>): Boolean =
        previous.isNotEmpty() && (certificates == previous ||
            (certificates.size == 1 && previous.size == 1 && history.containsAll(previous)))

    fun verify(release: ApkRelease, previous: ApkIdentity?) {
        checkInstall(packageId == release.packageId, "This download is for a different app.")
        checkInstall(versionCode == release.versionCode, "The downloaded version differs from this release.")
        checkInstall(certificates.isNotEmpty() && certificates == release.certificates,
            "The download has a different signer from this release.")
        checkInstall(previous == null || continues(previous.certificates), "This update has a different app signer.")
    }
}

internal fun ByteArray.hexDigest(): String = joinToString("") {
    (it.toInt() and 255).toString(16).padStart(2, '0')
}

internal const val MAX_APK_BYTES = 512L * 1024 * 1024
internal class ApkDownload(val release: ApkRelease) {
    @Volatile private var cancelled = false
    @Volatile private var connection: HttpsURLConnection? = null

    fun cancel() {
        cancelled = true
        connection?.disconnect()
    }

    fun checkActive() = checkInstall(!cancelled, "Install cancelled.")

    fun writeTo(file: File) {
        val expected = release.size
        checkInstall(expected == null || expected in 1..MAX_APK_BYTES, "This download is too large.")
        var uri = URI(release.url)
        repeat(6) {
            checkActive()
            checkInstall(uri.scheme.equals("https", true) && uri.host != null && uri.userInfo == null,
                "This app requires a secure download link.")
            val conn = uri.toURL().openConnection() as HttpsURLConnection
            connection = conn
            try {
                checkActive()
                conn.instanceFollowRedirects = false
                conn.connectTimeout = 15_000
                conn.readTimeout = 20_000
                conn.setRequestProperty("Accept-Encoding", "identity")
                val code = conn.responseCode
                if (code in listOf(301, 302, 303, 307, 308)) {
                    uri = uri.resolve(conn.getHeaderField("Location") ?: throw InstallProblem("The download link is unavailable."))
                    return@repeat
                }
                checkInstall(code == 200, "The download is unavailable. Try again later.")
                val length = conn.contentLengthLong
                checkInstall(length <= MAX_APK_BYTES && (expected == null || length < 0 || length == expected),
                    "The download did not match this release.")
                val planned = expected ?: length
                checkInstall(planned < 0 || file.parentFile!!.usableSpace >= planned * 2, "Free up space to install this app.")
                val digest = MessageDigest.getInstance("SHA-256")
                var written = 0L
                val limit = expected ?: MAX_APK_BYTES
                conn.inputStream.use { input ->
                    file.outputStream().use { output ->
                        val buffer = ByteArray(64 * 1024)
                        while (true) {
                            checkActive()
                            val n = input.read(buffer)
                            if (n < 0) break
                            written += n
                            checkInstall(written <= limit, "The download did not match this release.")
                            output.write(buffer, 0, n)
                            digest.update(buffer, 0, n)
                        }
                    }
                }
                checkInstall(expected == null || written == expected, "The download did not finish.")
                checkInstall(digest.digest().hexDigest() == release.sha256, "The download did not match this release.")
                return
            } finally {
                conn.disconnect()
                connection = null
            }
        }
        throw InstallProblem("The download link is unavailable.")
    }
}
