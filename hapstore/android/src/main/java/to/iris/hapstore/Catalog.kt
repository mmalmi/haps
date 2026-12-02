package to.iris.hapstore

import android.os.Build
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject

data class CatalogApp(
    val packageId: String, val publisher: String, val name: String, val summary: String,
    val icon: String? = null,
)
data class CatalogApk(val apk: ApkRelease, val releaseSigner: String, val releaseId: String)

internal object CatalogNative {
    init { System.loadLibrary("hapstore_catalog") }
    @JvmStatic external fun project(input: String): String
    @JvmStatic external fun validateUpgrade(installedPublisher: String, installedVersion: Long, publisher: String, version: Long): String?
}

/** Blocking queries for the UI's worker thread. Only shared Rust projections reach the UI. */
class Catalog {
    companion object {
        const val INDEXER = "44dc0ab0606436c14454d7ecf3581b7b4f1b48857fd9851896a07dcf2b72b2bb"
        private val client = OkHttpClient.Builder()
            .followRedirects(false)
            .connectTimeout(6, TimeUnit.SECONDS)
            .build()
    }

    private fun notes(kind: Int, limit: Int) = JSONObject()
        .put("kinds", JSONArray().put(kind)).put("limit", limit)

    private fun apps(filter: JSONObject, term: String): List<CatalogApp> {
        val result = JSONArray(CatalogNative.project(JSONObject()
            .put("op", "browse").put("events", query(filter))
            .put("abis", JSONArray(Build.SUPPORTED_ABIS.toList())).put("query", term).toString()))
        return (0 until result.length()).map {
            val a = result.getJSONObject(it)
            CatalogApp(a.getString("packageId"), a.getString("publisher"), a.getString("name"),
                a.getString("summary"), if (a.isNull("icon")) null else a.getString("icon"))
        }
    }

    fun browse(query: String = ""): List<CatalogApp> {
        val term = query.trim().take(200)
        val platforms = Build.SUPPORTED_ABIS.map { "android-$it" } + "android-universal"
        val filter = notes(32267, 48).put("#f", JSONArray(platforms))
        if (term.isNotEmpty()) filter.put("search", term)
        return apps(filter, term)
    }

    fun find(packageId: String, publisher: String): CatalogApp? {
        val filter = notes(32267, 1)
            .put("authors", JSONArray().put(publisher))
            .put("#d", JSONArray().put(packageId))
        return apps(filter, "").firstOrNull { it.packageId == packageId && it.publisher == publisher }
    }

    fun latest(app: CatalogApp): CatalogApk? {
        val filter = notes(30063, 24)
            .put("authors", JSONArray().put(app.publisher)).put("#i", JSONArray().put(app.packageId))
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
            ApkRelease(app.packageId, app.publisher, a.getString("version"), a.getLong("versionCode"),
                a.getString("sha256"), a.getJSONArray("certificates").strings().toSet(), a.getString("url"),
                if (a.isNull("size")) null else a.getLong("size")),
            a.getString("releaseSigner"), a.getString("releaseId")
        )
    }

    private fun JSONArray.strings() = (0 until length()).map { getString(it) }

    private fun query(filter: JSONObject): JSONArray {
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
                    failure = IOException("Catalog unavailable: " + (t.localizedMessage ?: "connection failed"), t)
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
