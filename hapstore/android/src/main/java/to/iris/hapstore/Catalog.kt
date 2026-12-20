package to.iris.hapstore

import android.os.Build
import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject

data class CatalogApp(
    val packageId: String,
    val publisher: String,
    val name: String,
    val summary: String,
    val icon: String? = null,
    val images: List<String> = emptyList(),
    val description: String = "",
    val createdAt: Long = 0L,
)

data class PublisherProfile(
    val name: String? = null,
    val picture: String? = null,
    val about: String? = null,
)

data class SocialStatus(
    val distance: Int? = null,
    val followedByFriends: Int = 0,
    val followersCount: Int = 0,
    val muted: Boolean = false,
    val overmuted: Boolean = false,
    val isRoot: Boolean = false,
)

data class CatalogApk(val apk: ApkRelease, val releaseSigner: String, val releaseId: String)

internal data class StoreChoice(
    val app: CatalogApp,
    val profile: PublisherProfile?,
    val social: SocialStatus?,
    val release: CatalogApk?,
) {
    val publisherName: String? get() = profile?.name
    val label: String get() = publisherName ?: "Publisher name unavailable"
    // This is a presentation comparison. Updates continue to bind to the actual verified publisher.
    val visibleIdentity get() = listOf(app.name, label, release?.apk?.version.orEmpty()).map { it.trim().lowercase() }
}

internal class PublisherLookupLimit : IOException()

internal object CatalogNative {
    init { System.loadLibrary("hapstore_catalog") }
    @JvmStatic external fun project(input: String): String
    @JvmStatic external fun artworkHash(url: String): ByteArray?
    @JvmStatic external fun openArtwork(url: String, data: ByteArray): ByteArray?
    @JvmStatic external fun loadSocialGraph(root: String, bytes: ByteArray): Boolean
    @JvmStatic external fun validateUpgrade(installedPublisher: String, installedVersion: Long, publisher: String, version: Long): String?
    @JvmStatic external fun initTransport(relaysJson: String, fipsSeedsJson: String, cacheDir: String): Boolean
    @JvmStatic external fun queryEvents(filtersJson: String, timeoutMs: Long): String
    @JvmStatic external fun transportStatus(): String
    @JvmStatic external fun pauseTransport(): Boolean
    @JvmStatic external fun resumeTransport(): Boolean
}

internal fun rankBrowseApps(
    apps: List<CatalogApp>,
    socials: Map<String, SocialStatus>,
    featuredPublisher: String = Catalog.FEATURED_PUBLISHER,
): List<CatalogApp> = apps.sortedWith(
    compareBy<CatalogApp>(
        { app ->
            val social = socials[app.publisher]
            when {
                social?.muted == true || social?.overmuted == true -> 3
                app.publisher == featuredPublisher -> 0
                social?.distance != null && social.distance <= 1 -> 0
                social?.distance != null && social.distance <= 2 -> 1
                else -> 2
            }
        },
        { app -> if (app.publisher == featuredPublisher) 0 else 1 },
        { app -> -app.createdAt },
        { app -> app.name.lowercase() },
        { app -> app.packageId },
    ),
)

/** Blocking queries for the UI's worker thread. Only shared Rust projections reach the UI. */
class Catalog(private val cacheDir: File? = null) {
    companion object {
        const val INDEXER = "44dc0ab0606436c14454d7ecf3581b7b4f1b48857fd9851896a07dcf2b72b2bb"
        const val FEATURED_PUBLISHER = "336f319763657d6b0e65a5b5876719e8c8dcdcf9396852be71ee26b73368b29b"
        const val PUBLIC_GRAPH_ROOT = "4523be58d395b1b196a9b8c82b038b6895cb02b683d0c253a955068dba1facd0"
        const val PUBLIC_GRAPH_SHA256 = "466d58a9d6ef2155539744666ed34dddec555afd4aec7b76addc401a80a8e519"
        private const val MAX_GRAPH_BYTES = 4L * 1024 * 1024
        private val transportLock = Any()
        @Volatile private var transportReady = false
        private val lifecycleExecutor = Executors.newSingleThreadExecutor { task ->
            Thread(task, "hapstore-transport-lifecycle").apply { isDaemon = true }
        }

        fun pauseTransport() {
            if (BuildConfig.FIXTURE_MODE || !transportReady) return
            lifecycleExecutor.execute {
                if (transportReady) runCatching { CatalogNative.pauseTransport() }
            }
        }

        fun resumeTransport() {
            if (BuildConfig.FIXTURE_MODE || !transportReady) return
            lifecycleExecutor.execute {
                if (transportReady) runCatching { CatalogNative.resumeTransport() }
            }
        }
        private val RESERVED_NAMES = mapOf(
            INDEXER to "Zapstore",
            "78ce6faa72264387284e647ba6938995735ec8c7d5c5a65737e55130f026307d" to "Zapstore",
        )
        private val releaseSlots = Semaphore(4)
        private val client = OkHttpClient.Builder()
            .followRedirects(false)
            .connectTimeout(6, TimeUnit.SECONDS)
            .readTimeout(12, TimeUnit.SECONDS)
            .build()
    }

    private val profileCache = ConcurrentHashMap<String, PublisherProfile>()
    private val socialCache = ConcurrentHashMap<String, SocialStatus>()
    private val graphLock = Any()
    @Volatile private var graphLoaded = false

    fun clearCaches() {
        profileCache.clear()
        socialCache.clear()
    }

    private fun notes(kind: Int, limit: Int) = JSONObject()
        .put("kinds", JSONArray().put(kind)).put("limit", limit)

    private fun platforms() = Build.SUPPORTED_ABIS.map { "android-$it" } + "android-universal"

    private fun ensureTransport() {
        if (BuildConfig.FIXTURE_MODE || transportReady) return
        synchronized(transportLock) {
            if (transportReady) return
            val relays = BuildConfig.CATALOG_RELAYS.split(",").map { it.trim() }.filter { it.isNotEmpty() }
            val seeds = BuildConfig.FIPS_SEEDS.split(",").map { it.trim() }.filter { it.isNotEmpty() }
            if (!CatalogNative.initTransport(
                    JSONArray(relays).toString(),
                    JSONArray(seeds).toString(),
                    cacheDir?.absolutePath.orEmpty(),
                )
            ) {
                throw IOException("Iris App Store couldn't start its catalog transport.")
            }
            transportReady = true
        }
    }

    private fun apps(filters: List<JSONObject>, term: String, requireCompletePage: Boolean = false): List<CatalogApp> {
        val records = query(filters)
        // The relay can stop at the request limit. That page cannot establish an unambiguous publisher.
        if (requireCompletePage && filters.size == 1 && records.length() >= filters[0].getInt("limit")) {
            throw PublisherLookupLimit()
        }
        val result = JSONArray(CatalogNative.project(JSONObject()
            .put("op", "browse").put("events", records)
            .put("abis", JSONArray(Build.SUPPORTED_ABIS.toList())).put("query", term).toString()))
        return (0 until result.length()).map {
            val a = result.getJSONObject(it)
            val id = a.getString("packageId")
            CatalogApp(
                packageId = id,
                publisher = a.getString("publisher"),
                name = a.getString("name").displayText(id) ?: "Unnamed app",
                summary = a.getString("summary").displayText(id).orEmpty(),
                icon = if (a.isNull("icon")) null else a.getString("icon"),
                images = a.optJSONArray("images")?.let { images -> List(images.length()) { images.getString(it) } }.orEmpty(),
                description = a.optString("description").displayText(id).orEmpty(),
                createdAt = a.optLong("createdAt", 0L),
            )
        }
    }

    private fun apps(filter: JSONObject, term: String, requireCompletePage: Boolean = false): List<CatalogApp> =
        apps(listOf(filter), term, requireCompletePage)

    fun browse(query: String = ""): List<CatalogApp> {
        val term = query.trim().take(200)
        val platformList = JSONArray(platforms())
        if (term.isEmpty() && !BuildConfig.FIXTURE_MODE) {
            val general = notes(32267, 48).put("#f", platformList)
            val featured = notes(32267, 32)
                .put("authors", JSONArray().put(FEATURED_PUBLISHER))
                .put("#f", platformList)
            val loaded = apps(listOf(general, featured), "")
            val statuses = if (graphLoaded) {
                runCatching { social(loaded.map { it.publisher }.toSet()) }.getOrDefault(emptyMap())
            } else {
                emptyMap()
            }
            return rankBrowseApps(loaded, statuses)
        }
        val filter = notes(32267, 48).put("#f", platformList)
        if (term.isNotEmpty()) filter.put("search", term)
        return apps(filter, term)
    }

    internal suspend fun checkSelfUpdate(
        packageId: String,
        publisher: String,
        installedVersionCode: Long,
        installedCertificates: Set<String>,
    ): StoreChoice? {
        if (publisher.isEmpty()) return null
        val found = choices(packageId, publisher)
        return found.firstOrNull { choice ->
            val apk = choice.release?.apk ?: return@firstOrNull false
            apk.packageId == packageId &&
                apk.publisher == publisher &&
                apk.versionCode > installedVersionCode &&
                (installedCertificates.isEmpty() ||
                    apk.certificates == installedCertificates ||
                    (apk.certificates.size == 1 && installedCertificates.size == 1))
        }
    }

    fun byPublisher(publisher: String): List<CatalogApp> {
        val filter = notes(32267, 64)
            .put("authors", JSONArray().put(publisher))
            .put("#f", JSONArray(platforms()))
        return apps(filter, "").filter { it.publisher == publisher }
    }

    fun find(packageId: String, publisher: String): CatalogApp? {
        val filter = notes(32267, 1)
            .put("authors", JSONArray().put(publisher))
            .put("#d", JSONArray().put(packageId))
        return apps(filter, "").firstOrNull { it.packageId == packageId && it.publisher == publisher }
    }

    private fun findInstalled(packageId: String): List<CatalogApp> {
        val filter = notes(32267, 64).put("#d", JSONArray().put(packageId))
        return apps(filter, "", requireCompletePage = true).filter { it.packageId == packageId }
    }

    fun profiles(publishers: Set<String>): Map<String, PublisherProfile> {
        if (publishers.isEmpty()) return emptyMap()
        val missing = publishers.filter { !profileCache.containsKey(it) }
        if (missing.isNotEmpty()) {
            val projected = try {
                val filter = notes(0, missing.size.coerceAtMost(128))
                    .put("authors", JSONArray(missing.take(128)))
                val records = query(filter)
                JSONObject(CatalogNative.project(JSONObject().put("op", "profiles").put("events", records).toString()))
            } catch (_: IOException) {
                null
            }
            if (projected != null) {
                for (key in missing) {
                    val obj = projected.optJSONObject(key)
                    val reserved = RESERVED_NAMES[key]
                    val rawName = obj?.optString("name")?.trim().orEmpty()
                    val name = reserved ?: rawName.takeUnless {
                        it.isEmpty() || it.equals("Zapstore", ignoreCase = true)
                    }?.displayText()
                    val picture = obj?.optString("picture")?.trim()?.takeIf { it.isNotEmpty() }
                    val about = obj?.optString("about")?.displayText()
                    profileCache[key] = PublisherProfile(name = name, picture = picture, about = about)
                }
            } else {
                for (key in missing) {
                    RESERVED_NAMES[key]?.let { reserved ->
                        profileCache.putIfAbsent(key, PublisherProfile(name = reserved))
                    }
                }
            }
        }
        return publishers.mapNotNull { key ->
            val profile = profileCache[key] ?: RESERVED_NAMES[key]?.let { PublisherProfile(name = it) }
            profile?.let { key to it }
        }.toMap()
    }

    fun ensureSocialGraph(): Boolean {
        if (graphLoaded) return true
        synchronized(graphLock) {
            if (graphLoaded) return true
            val snapshotUrl = BuildConfig.SOCIAL_GRAPH_URL
            if (snapshotUrl.isNotEmpty()) {
                val cached = cacheDir?.let { File(it, "socialGraph.bin") }
                val bytes = readVerifiedSnapshot(cached) ?: downloadVerifiedSnapshot(snapshotUrl, cached)
                if (bytes != null && CatalogNative.loadSocialGraph(PUBLIC_GRAPH_ROOT, bytes)) {
                    graphLoaded = true
                    return true
                }
                return false
            }
            // Fixture mode: verify signed kind-3 / kind-10000 events served by the local loopback relay.
            return try {
                val filter = JSONObject()
                    .put("kinds", JSONArray().put(3).put(10000))
                    .put("limit", 32)
                val records = query(filter)
                CatalogNative.project(JSONObject()
                    .put("op", "socialEvents")
                    .put("root", PUBLIC_GRAPH_ROOT)
                    .put("events", records)
                    .toString())
                graphLoaded = true
                true
            } catch (_: IOException) {
                false
            }
        }
    }

    private fun readVerifiedSnapshot(file: File?): ByteArray? {
        if (file == null || !file.isFile || file.length() !in 1..MAX_GRAPH_BYTES) return null
        return try {
            val bytes = file.readBytes()
            val digest = MessageDigest.getInstance("SHA-256").digest(bytes).hexDigest()
            bytes.takeIf { digest == PUBLIC_GRAPH_SHA256 }
        } catch (_: IOException) {
            null
        }
    }

    private fun downloadVerifiedSnapshot(url: String, destination: File?): ByteArray? {
        return try {
            client.newCall(Request.Builder().url(url).build()).execute().use { response ->
                if (!response.isSuccessful || response.body.contentLength() > MAX_GRAPH_BYTES) return null
                val source = response.body.source()
                if (source.request(MAX_GRAPH_BYTES + 1)) return null
                val bytes = source.readByteArray()
                val digest = MessageDigest.getInstance("SHA-256").digest(bytes).hexDigest()
                if (digest != PUBLIC_GRAPH_SHA256) return null
                if (destination != null) {
                    try {
                        destination.parentFile?.mkdirs()
                        val temp = File(destination.parentFile, "${destination.name}.tmp")
                        temp.writeBytes(bytes)
                        temp.renameTo(destination)
                    } catch (_: IOException) {
                        // Memory load still succeeds if disk cache write fails.
                    }
                }
                bytes
            }
        } catch (_: IOException) {
            null
        }
    }

    fun social(publishers: Set<String>): Map<String, SocialStatus> {
        if (publishers.isEmpty() || !ensureSocialGraph()) return emptyMap()
        val missing = publishers.filter { !socialCache.containsKey(it) }
        if (missing.isNotEmpty()) {
            val projected = try {
                JSONObject(CatalogNative.project(JSONObject()
                    .put("op", "social")
                    .put("publishers", JSONArray(missing))
                    .toString()))
            } catch (_: RuntimeException) {
                return publishers.mapNotNull { key -> socialCache[key]?.let { key to it } }.toMap()
            }
            for (key in missing) {
                val obj = projected.optJSONObject(key)
                socialCache[key] = if (obj != null) {
                    SocialStatus(
                        distance = if (obj.isNull("distance")) null else obj.optInt("distance"),
                        followedByFriends = obj.optInt("followedByFriends", 0),
                        followersCount = obj.optInt("followersCount", 0),
                        muted = obj.optBoolean("muted", false),
                        overmuted = obj.optBoolean("overmuted", false),
                        isRoot = obj.optBoolean("isRoot", false),
                    )
                } else {
                    SocialStatus()
                }
            }
        }
        return publishers.mapNotNull { key -> socialCache[key]?.let { key to it } }.toMap()
    }

    internal suspend fun choices(packageId: String, publisher: String?, listing: CatalogApp? = null): List<StoreChoice> = withTimeoutOrNull(25_000) {
        val apps = runInterruptible(Dispatchers.IO) {
            when {
                listing != null -> listOf(listing)
                publisher != null -> listOfNotNull(find(packageId, publisher))
                else -> findInstalled(packageId)
            }
        }
        val pubkeys = apps.map { it.publisher }.toSet()
        val profilesJob = async { runInterruptible(Dispatchers.IO) { profiles(pubkeys) } }
        val socialJob = async { runInterruptible(Dispatchers.IO) { social(pubkeys) } }
        apps.map { app ->
            async {
                val release = releaseSlots.withPermit { runInterruptible(Dispatchers.IO) { latest(app) } }
                val rawProfile = profilesJob.await()[app.publisher]
                val safeProfile = rawProfile?.copy(
                    name = rawProfile.name.displayText(app.packageId),
                    about = rawProfile.about.displayText(app.packageId),
                )
                StoreChoice(app, safeProfile, socialJob.await()[app.publisher], release)
            }
        }.awaitAll()
    } ?: throw IOException("The app store took too long to respond.")

    fun latest(app: CatalogApp): CatalogApk? {
        val filter = notes(30063, 24)
            .put("authors", JSONArray(listOf(app.publisher, INDEXER).distinct())).put("#i", JSONArray().put(app.packageId))
        val records = query(filter)
        val projection = JSONObject().put("events", records)
            .put("packageId", app.packageId).put("publisher", app.publisher)
        val ids = JSONArray(CatalogNative.project(projection.put("op", "assets").toString())).strings()
        if (ids.isEmpty()) return null
        val assets = JSONArray()
        var bytes = 0
        for (batch in ids.chunked(64)) {
            val recordsInBatch = query(notes(3063, batch.size).put("ids", JSONArray(batch)))
            for (i in 0 until recordsInBatch.length()) {
                val record = recordsInBatch.getJSONObject(i)
                bytes += record.toString().length
                if (bytes > 3 * 1024 * 1024) throw IOException("Catalog asset metadata exceeds the size limit")
                assets.put(record)
            }
        }
        val compatible = CatalogNative.project(projection.put("op", "latest")
            .put("assets", assets).put("abis", JSONArray(Build.SUPPORTED_ABIS.toList()))
            .put("sdk", Build.VERSION.SDK_INT).toString())
        if (compatible == "null") return null
        val a = JSONObject(compatible)
        return CatalogApk(
            ApkRelease(app.packageId, app.publisher, a.getString("version").displayText(app.packageId) ?: "Unknown version", a.getLong("versionCode"),
                a.getString("sha256"), a.getJSONArray("certificates").strings().toSet(), a.getString("url"),
                if (a.isNull("size")) null else a.getLong("size")),
            a.getString("releaseSigner"), a.getString("releaseId")
        )
    }

    private fun JSONArray.strings() = (0 until length()).map { getString(it) }

    private fun query(filter: JSONObject): JSONArray = query(listOf(filter))

    private fun query(filters: List<JSONObject>): JSONArray {
        if (filters.isEmpty()) return JSONArray()
        if (!BuildConfig.FIXTURE_MODE) {
            ensureTransport()
            val encoded = JSONArray().apply { filters.forEach { put(it) } }.toString()
            return JSONArray(CatalogNative.queryEvents(encoded, 8_000L))
        }
        val merged = JSONArray()
        val seen = HashSet<String>()
        for (filter in filters) {
            val batch = queryFixtureLoopback(filter)
            for (i in 0 until batch.length()) {
                val event = batch.optJSONObject(i) ?: continue
                val id = event.optString("id")
                if (id.isEmpty() || seen.add(id)) merged.put(event)
            }
        }
        return merged
    }

    private fun queryFixtureLoopback(filter: JSONObject): JSONArray {
        val request = Request.Builder().url(BuildConfig.CATALOG_RELAY).build()
        val limit = filter.getInt("limit")
        val results = JSONArray()
        val finished = CountDownLatch(1)
        var failure: IOException? = null
        var bytes = 0
        val socket = client.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                webSocket.send(JSONArray().put("REQ").put("catalog").put(filter).toString())
            }

            // OkHttp serializes socket callbacks. The latch publishes the completed result to the caller.
            override fun onMessage(webSocket: WebSocket, text: String) {
                if (finished.count == 0L) return
                bytes += text.length
                if (text.length > 256 * 1024 || bytes > 3 * 1024 * 1024) {
                    failure = IOException("Catalog response exceeds the size limit")
                    finished.countDown()
                    return
                }
                val msg = try { JSONArray(text) } catch (_: org.json.JSONException) { return }
                if (msg.optString(1) != "catalog") return
                when (msg.optString(0)) {
                    "EVENT" -> {
                        msg.optJSONObject(2)?.let { results.put(it) }
                        if (results.length() == limit) finished.countDown()
                    }
                    "EOSE" -> finished.countDown()
                    "CLOSED" -> {
                        failure = IOException("Catalog relay declined the request")
                        finished.countDown()
                    }
                }
            }

            override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                if (finished.count != 0L) {
                    failure = IOException("Catalog connection closed before completing the request")
                    finished.countDown()
                }
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                if (finished.count != 0L) {
                    failure = IOException("Iris App Store couldn’t reach the app store. Try again.", t)
                    finished.countDown()
                }
            }
        })
        var complete = false
        try {
            if (!finished.await(10, TimeUnit.SECONDS)) throw IOException("Catalog request timed out")
            failure?.let { throw it }
            complete = true
            return results
        } finally {
            if (complete) socket.close(1000, null) else socket.cancel()
        }
    }
}
