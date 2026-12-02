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
)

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
        require(packageId == release.packageId) { "APK package ID differs from the listing." }
        require(versionCode == release.versionCode) { "APK version code differs from the listing." }
        require(certificates.isNotEmpty() && certificates == release.certificates) {
            "APK signing certificates differ from the listing."
        }
        require(previous == null || continues(previous.certificates)) {
            "APK signing certificates do not match the installed app."
        }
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

    fun checkActive() = check(!cancelled) { "Install cancelled." }

    fun writeTo(file: File) {
        val expected = release.size
        require(expected == null || expected in 1..MAX_APK_BYTES) { "Unsupported APK size (limit 512 MiB)." }
        var uri = URI(release.url)
        repeat(6) {
            checkActive()
            require(uri.scheme.equals("https", true) && uri.host != null && uri.userInfo == null) {
                "APK download requires HTTPS."
            }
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
                    uri = uri.resolve(requireNotNull(conn.getHeaderField("Location")) { "Missing redirect URL." })
                    return@repeat
                }
                check(code == 200) { "APK download returned HTTP $code." }
                val length = conn.contentLengthLong
                require(length <= MAX_APK_BYTES && (expected == null || length < 0 || length == expected)) {
                    "APK download size differs from the listing or exceeds 512 MiB."
                }
                val planned = expected ?: length
                check(planned < 0 || file.parentFile!!.usableSpace >= planned * 2) { "Insufficient space for the APK." }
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
                            check(written <= limit) { "APK exceeds its download limit." }
                            output.write(buffer, 0, n)
                            digest.update(buffer, 0, n)
                        }
                    }
                }
                check(expected == null || written == expected) { "APK download is incomplete." }
                check(digest.digest().hexDigest() == release.sha256) { "APK hash differs from the signed listing." }
                return
            } finally {
                conn.disconnect()
                connection = null
            }
        }
        error("Too many APK download redirects.")
    }
}
