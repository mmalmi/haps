package to.iris.hapstore

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.core.graphics.drawable.toBitmap
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import okhttp3.OkHttpClient
import okhttp3.Request
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

private object Artwork {
    private const val limit = 2L * 1024 * 1024
    private val cache = object : LruCache<String, Bitmap>(6 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
    }
    private val fetches = Semaphore(4)
    private val http = OkHttpClient.Builder().followRedirects(false)
        .callTimeout(8, TimeUnit.SECONDS).build()

    suspend fun load(url: String): Bitmap? {
        cache.get(url)?.let { return it }
        return fetches.withPermit {
            runInterruptible(Dispatchers.IO) {
                cache.get(url)?.let { return@runInterruptible it }
                // Rust has already checked the signed URL's host and content-addressed path.
                val first = http.newCall(Request.Builder().url(url).build()).execute()
                val image = if (first.isRedirect) first.use {
                    val destination = first.header("Location")?.let(first.request.url::resolve)
                    // The public catalog CDN currently delegates original files to this edge.
                    if (destination == null || destination.scheme != "https" || destination.port != 443 ||
                        destination.host != "zsapk.b-cdn.net" || destination.username.isNotEmpty() ||
                        destination.password.isNotEmpty()) return@runInterruptible null
                    http.newCall(Request.Builder().url(destination).build()).execute()
                } else first
                image.use { response ->
                    if (!response.isSuccessful || response.body.contentLength() > limit) return@use null
                    val source = response.body.source()
                    if (source.request(limit + 1)) return@use null
                    val bytes = source.readByteArray()
                    val digest = MessageDigest.getInstance("SHA-256").digest(bytes).hexDigest()
                    if (digest != url.substringAfterLast('/').substringBefore('.')) return@use null
                    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                    if (bounds.outWidth !in 1..8192 || bounds.outHeight !in 1..8192) return@use null
                    val options = BitmapFactory.Options()
                    while (maxOf(bounds.outWidth, bounds.outHeight) / options.inSampleSize.coerceAtLeast(1) > 320) {
                        options.inSampleSize = options.inSampleSize.coerceAtLeast(1) * 2
                    }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)?.also { cache.put(url, it) }
                }
            }
        }
    }
}

private val palette = listOf(
    0xFF553D78 to 0xFFB0799C, 0xFF15575C to 0xFF62A58C,
    0xFF3B5187 to 0xFF839ACF, 0xFF925027 to 0xFFD49D57,
    0xFF864160 to 0xFFD58997, 0xFF4A6144 to 0xFF96AF71,
)

@Composable
internal fun AppIcon(name: String, id: String, url: String?, size: Dp, installed: Boolean = false) {
    val context = LocalContext.current
    val bitmap by produceState<Bitmap?>(null, url, installed, id) {
        value = null
        if (installed) {
            value = runInterruptible(Dispatchers.IO) {
                try { context.packageManager.getApplicationIcon(id).toBitmap(144, 144) }
                catch (_: android.content.pm.PackageManager.NameNotFoundException) { null }
            }
        }
        if (value == null && url != null) {
            value = try { Artwork.load(url) }
            catch (e: CancellationException) { throw e }
            catch (_: java.io.IOException) { null }
        }
    }
    val (start, end) = palette[Math.floorMod(id.hashCode(), palette.size)]
    Box(Modifier.size(size).clip(RoundedCornerShape(24)).background(
        Brush.linearGradient(listOf(Color(start), Color(end)))), contentAlignment = Alignment.Center) {
        val art = bitmap
        if (art != null) Image(art.asImageBitmap(), null, Modifier.size(size), contentScale = ContentScale.Crop)
        else Text(name.take(1).uppercase(), color = Color.White, fontWeight = FontWeight.Bold,
            fontSize = (size.value * 0.43f).sp)
    }
}
