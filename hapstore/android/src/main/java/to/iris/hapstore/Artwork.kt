package to.iris.hapstore

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.graphics.drawable.toBitmap
import java.security.MessageDigest
import java.util.Base64
import java.util.concurrent.TimeUnit
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import okhttp3.OkHttpClient
import okhttp3.Request

private const val IMGPROXY_KEY_HEX = "f66233cb160ea07078ff28099bfa3e3e654bc10aa4a745e12176c433d79b8996"
private const val IMGPROXY_SALT_HEX = "5e608e60945dcd2a787e8465d76ba34149894765061d39287609fb9d776caa0c"

private fun hexToBytes(hex: String): ByteArray = ByteArray(hex.length / 2) { i ->
    ((Character.digit(hex[i * 2], 16) shl 4) + Character.digit(hex[i * 2 + 1], 16)).toByte()
}

private val imgproxyKeyBytes = hexToBytes(IMGPROXY_KEY_HEX)
private val imgproxySaltBytes = hexToBytes(IMGPROXY_SALT_HEX)

internal fun imgproxyAvatarUrl(src: String, edge: Int, proxyBase: String = BuildConfig.IMGPROXY_URL): String? {
    val cleanBase = proxyBase.trimEnd('/')
    if (cleanBase.isEmpty() || edge !in 1..256) return null
    val trimmed = src.trim()
    if (!trimmed.startsWith("https://", ignoreCase = true) || trimmed.length > 2048) return null
    val encoded = Base64.getUrlEncoder().withoutPadding().encodeToString(trimmed.toByteArray(Charsets.UTF_8))
    val path = "/rs:fill:$edge:$edge/dpr:1/$encoded.png"
    val mac = Mac.getInstance("HmacSHA256").apply {
        init(SecretKeySpec(imgproxyKeyBytes, "HmacSHA256"))
    }
    mac.update(imgproxySaltBytes)
    mac.update(path.toByteArray(Charsets.UTF_8))
    val signature = Base64.getUrlEncoder().withoutPadding().encodeToString(mac.doFinal())
    return "$cleanBase/$signature$path"
}

private object Artwork {
    private val cache = object : LruCache<String, Bitmap>(16 * 1024 * 1024) {
        override fun sizeOf(key: String, value: Bitmap) = value.allocationByteCount
    }
    private val fetches = Semaphore(4)
    private val http = OkHttpClient.Builder().followRedirects(false)
        .callTimeout(8, TimeUnit.SECONDS).build()

    fun peek(url: String?, edge: Int = 320): Bitmap? = url?.let { cache.get("$edge:$it") }

    fun peekAvatar(url: String?, edge: Int = 128): Bitmap? = url?.let { cache.get("avatar:$edge:$it") }

    fun peekInstalledIcon(packageId: String): Bitmap? = cache.get("pkg:$packageId")

    suspend fun loadInstalledIcon(context: android.content.Context, packageId: String): Bitmap? {
        val key = "pkg:$packageId"
        cache.get(key)?.let { return it }
        return runInterruptible(Dispatchers.IO) {
            cache.get(key)?.let { return@runInterruptible it }
            try { context.packageManager.getApplicationIcon(packageId).toBitmap(144, 144) }
            catch (_: android.content.pm.PackageManager.NameNotFoundException) { null }
                ?.also { cache.put(key, it) }
        }
    }

    suspend fun load(url: String, edge: Int = 320): Bitmap? {
        val key = "$edge:$url"
        val encrypted = url.startsWith("htree://")
        val limit = if (encrypted) 2L * 1024 * 1024 + 16 else (if (edge <= 320) 2L else 4L) * 1024 * 1024
        cache.get(key)?.let { return it }
        return fetches.withPermit {
            runInterruptible(Dispatchers.IO) {
                cache.get(key)?.let { return@runInterruptible it }
                // Rust has already checked the signed URL's host and content-addressed path.
                val sourceUrl = if (encrypted) {
                    val hash = CatalogNative.artworkHash(url) ?: return@runInterruptible null
                    "https://cdn.iris.to/${hash.hexDigest()}.bin"
                } else url
                val first = http.newCall(Request.Builder().url(sourceUrl).build()).execute()
                val image = if (first.isRedirect) first.use {
                    val destination = first.header("Location")?.let(first.request.url::resolve)
                    // The public catalog CDN currently delegates original files to this edge.
                    if (first.request.url.host != "cdn.zapstore.dev" || destination == null ||
                        destination.scheme != "https" || destination.port != 443 ||
                        destination.host != "zsapk.b-cdn.net" || destination.username.isNotEmpty() ||
                        destination.password.isNotEmpty()) return@runInterruptible null
                    http.newCall(Request.Builder().url(destination).build()).execute()
                } else first
                image.use { response ->
                    if (!response.isSuccessful || response.body.contentLength() > limit) return@use null
                    val source = response.body.source()
                    if (source.request(limit + 1)) return@use null
                    val data = source.readByteArray()
                    val bytes = if (encrypted) {
                        CatalogNative.openArtwork(url, data) ?: return@use null
                    } else {
                        val digest = MessageDigest.getInstance("SHA-256").digest(data).hexDigest()
                        if (digest != url.substringAfterLast('/').substringBefore('.')) return@use null
                        data
                    }
                    decodeBounded(bytes, edge, 8192)?.also { cache.put(key, it) }
                }
            }
        }
    }

    suspend fun loadAvatar(url: String, edge: Int = 128): Bitmap? {
        val proxied = imgproxyAvatarUrl(url, edge) ?: return null
        val key = "avatar:$edge:$url"
        val limit = 512L * 1024
        cache.get(key)?.let { return it }
        return fetches.withPermit {
            runInterruptible(Dispatchers.IO) {
                cache.get(key)?.let { return@runInterruptible it }
                http.newCall(Request.Builder().url(proxied).build()).execute().use { response ->
                    if (!response.isSuccessful || response.body.contentLength() > limit) return@use null
                    val source = response.body.source()
                    if (source.request(limit + 1)) return@use null
                    val bytes = source.readByteArray()
                    decodeBounded(bytes, edge, 1024)?.also { cache.put(key, it) }
                }
            }
        }
    }

    private fun decodeBounded(bytes: ByteArray, edge: Int, maxDim: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth !in 1..maxDim || bounds.outHeight !in 1..maxDim) return null
        val options = BitmapFactory.Options()
        while (maxOf(bounds.outWidth, bounds.outHeight) / options.inSampleSize.coerceAtLeast(1) > edge) {
            options.inSampleSize = options.inSampleSize.coerceAtLeast(1) * 2
        }
        return BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options)
    }
}

internal enum class SocialBadgeKind { CHECK, WARNING, MUTED }

internal data class SocialBadgeVisual(
    val colorHex: Long,
    val kind: SocialBadgeKind,
    val label: String,
)

/** Match @iris/svelte-ui SocialDistanceBadge and catalog-web relationships.ts rules. */
internal fun socialBadgeVisual(status: SocialStatus?): SocialBadgeVisual? {
    if (status == null) return null
    if (status.muted) return SocialBadgeVisual(0xFFFF453AL, SocialBadgeKind.MUTED, "Muted in the social graph")
    if (status.isRoot) return null
    if (status.distance == 1) {
        return SocialBadgeVisual(0xFF0A84FFL, SocialBadgeKind.CHECK, "Direct connection in the social graph")
    }
    if (status.overmuted) {
        return SocialBadgeVisual(0xFFD68B00L, SocialBadgeKind.WARNING, "More mutes than follows in the social graph")
    }
    if (status.distance == 2 && status.followedByFriends > 0) {
        val count = status.followedByFriends
        val label = "Followed by $count ${if (count == 1) "account" else "accounts"} in the social graph"
        val color = if (count > 10) 0xFFD4A017L else 0xFF8E8E93L
        return SocialBadgeVisual(color, SocialBadgeKind.CHECK, label)
    }
    return null
}

internal fun socialRelationCaption(status: SocialStatus?): String? {
    if (status == null) return null
    if (status.muted) return "Muted in the social graph"
    if (status.overmuted && status.distance != 1 && !status.isRoot) {
        return "More mutes than follows in the social graph"
    }
    if (status.distance == 1) {
        return if (status.followedByFriends > 0) {
            "Direct connection · followed by ${status.followedByFriends} in the social graph"
        } else {
            "Direct connection in the social graph"
        }
    }
    if (status.followedByFriends > 0) {
        val n = status.followedByFriends
        return "Followed by $n ${if (n == 1) "account" else "accounts"} in the social graph"
    }
    if (status.distance != null && status.distance > 2) {
        return "${status.distance} follow steps away"
    }
    return null
}

@Composable
internal fun SocialBadge(visual: SocialBadgeVisual, size: Dp, ringColor: Color, modifier: Modifier = Modifier) {
    Canvas(modifier.size(size).semantics { contentDescription = visual.label }) {
        val r = this.size.minDimension / 2f
        val center = Offset(r, r)
        drawCircle(color = ringColor, radius = r, center = center)
        val innerR = (r - 1.4.dp.toPx()).coerceAtLeast(r * 0.72f)
        drawCircle(color = Color(visual.colorHex), radius = innerR, center = center)
        val stroke = (innerR * 0.28f).coerceAtLeast(1.3.dp.toPx())
        when (visual.kind) {
            SocialBadgeKind.CHECK -> {
                val path = Path().apply {
                    moveTo(center.x - innerR * 0.44f, center.y + innerR * 0.03f)
                    lineTo(center.x - innerR * 0.11f, center.y + innerR * 0.36f)
                    lineTo(center.x + innerR * 0.46f, center.y - innerR * 0.30f)
                }
                drawPath(path, Color.White, style = Stroke(stroke, cap = StrokeCap.Round, join = StrokeJoin.Round))
            }
            SocialBadgeKind.WARNING -> {
                drawLine(
                    Color.White,
                    Offset(center.x, center.y - innerR * 0.42f),
                    Offset(center.x, center.y + innerR * 0.08f),
                    strokeWidth = stroke,
                    cap = StrokeCap.Round,
                )
                drawCircle(Color.White, radius = stroke * 0.58f, center = Offset(center.x, center.y + innerR * 0.38f))
            }
            SocialBadgeKind.MUTED -> {
                val d = innerR * 0.34f
                drawLine(Color.White, Offset(center.x - d, center.y - d), Offset(center.x + d, center.y + d), stroke, StrokeCap.Round)
                drawLine(Color.White, Offset(center.x + d, center.y - d), Offset(center.x - d, center.y + d), stroke, StrokeCap.Round)
            }
        }
    }
}

private fun initialsOf(name: String?): String {
    val words = name?.trim()?.split(Regex("""\s+"""))?.filter { it.isNotEmpty() }.orEmpty()
    if (words.isEmpty()) return ""
    val letters = words.take(2).mapNotNull { w -> w.firstOrNull { it.isLetterOrDigit() }?.uppercaseChar() }.joinToString("")
    return letters.ifEmpty { words.first().take(1).uppercase() }
}

@Composable
internal fun PublisherAvatar(
    pubkey: String,
    name: String?,
    picture: String?,
    size: Dp,
    social: SocialStatus?,
    ringColor: Color = MaterialTheme.colorScheme.surface,
) {
    val cached = remember(picture) { Artwork.peekAvatar(picture, 128) }
    val bitmap by produceState<Bitmap?>(cached, picture) {
        if (value == null && picture != null) {
            value = try { Artwork.loadAvatar(picture, 128) }
            catch (e: CancellationException) { throw e }
            catch (_: java.io.IOException) { null }
        } else if (picture == null) {
            value = null
        }
    }
    val (start, end) = palette[Math.floorMod(pubkey.hashCode(), palette.size)]
    val badge = socialBadgeVisual(social)
    val badgeSize = (size * 0.46f).coerceIn(12.dp, 22.dp)
    Box(Modifier.size(size)) {
        val art = bitmap
        val bgModifier = if (art != null) {
            Modifier.size(size).clip(CircleShape)
        } else {
            Modifier.size(size).clip(CircleShape)
                .background(Brush.linearGradient(listOf(Color(start), Color(end))))
        }
        Box(bgModifier, contentAlignment = Alignment.Center) {
            if (art != null) {
                Image(art.asImageBitmap(), null, Modifier.size(size), contentScale = ContentScale.Crop)
            } else {
                val initials = initialsOf(name)
                if (initials.isNotEmpty()) {
                    Text(
                        initials,
                        color = Color.White,
                        fontWeight = FontWeight.Bold,
                        fontSize = (size.value * 0.38f).sp,
                        maxLines = 1,
                    )
                } else {
                    Canvas(Modifier.size(size * 0.52f)) {
                        val w = this.size.width
                        val h = this.size.height
                        drawCircle(Color.White.copy(alpha = 0.85f), radius = w * 0.22f, center = Offset(w * 0.5f, h * 0.32f))
                        drawCircle(Color.White.copy(alpha = 0.85f), radius = w * 0.36f, center = Offset(w * 0.5f, h * 0.96f))
                    }
                }
            }
        }
        if (badge != null) {
            SocialBadge(
                visual = badge,
                size = badgeSize,
                ringColor = ringColor,
                modifier = Modifier.align(Alignment.TopEnd).offset(x = 2.dp, y = (-2).dp),
            )
        }
    }
}

@Composable
internal fun PublisherChip(
    pubkey: String,
    profile: PublisherProfile?,
    social: SocialStatus?,
    avatarSize: Dp = 20.dp,
    textColor: Color = MaterialTheme.colorScheme.onSurfaceVariant,
    ringColor: Color = MaterialTheme.colorScheme.surface,
    onClick: (() -> Unit)? = null,
) {
    val displayName = profile?.name ?: "Publisher"
    val baseModifier = if (onClick != null) {
        Modifier.clip(RoundedCornerShape(999.dp))
            .clickable(onClickLabel = "Open publisher profile", onClick = onClick)
    } else Modifier
    Row(
        baseModifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        PublisherAvatar(pubkey, profile?.name, profile?.picture, avatarSize, social, ringColor)
        Text(
            displayName,
            style = MaterialTheme.typography.labelMedium,
            color = textColor,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun ListingScreenshots(name: String, images: List<String>) {
    var expanded by remember(images) { mutableStateOf<Pair<Int, Bitmap>?>(null) }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text("Screenshots", style = MaterialTheme.typography.titleMedium)
        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            itemsIndexed(images, key = { _, url -> url }) { index, url ->
                val cached = remember(url) { Artwork.peek(url, 960) }
                val result by produceState<Result<Bitmap?>?>(cached?.let { Result.success(it) }, url) {
                    if (value != null) return@produceState
                    value = try { Result.success(Artwork.load(url, 960)) }
                    catch (e: CancellationException) { throw e }
                    catch (e: java.io.IOException) { Result.failure(e) }
                }
                val art = result?.getOrNull()
                if (art != null) {
                    val ratio = (art.width.toFloat() / art.height.coerceAtLeast(1)).coerceIn(0.42f, 1.85f)
                    val boxWidth = (224f * ratio).dp
                    Box(Modifier.width(boxWidth).height(224.dp).clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.surfaceVariant), contentAlignment = Alignment.Center) {
                        Image(art.asImageBitmap(), "$name screenshot ${index + 1}",
                            Modifier.fillMaxWidth().height(224.dp).clickable(onClickLabel = "Enlarge screenshot") {
                                expanded = index to art
                            }, contentScale = ContentScale.Crop)
                    }
                } else {
                    Box(Modifier.width(126.dp).height(224.dp).clip(RoundedCornerShape(12.dp))
                        .background(MaterialTheme.colorScheme.surfaceVariant), contentAlignment = Alignment.Center) {
                        if (result != null) {
                            Text("Unavailable",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
        }
    }
    expanded?.let { (index, art) ->
        AlertDialog(onDismissRequest = { expanded = null },
            text = { Image(art.asImageBitmap(), "$name screenshot ${index + 1}",
                Modifier.fillMaxWidth().heightIn(max = 480.dp), contentScale = ContentScale.Fit) },
            confirmButton = { TextButton(onClick = { expanded = null }) { Text("Close") } })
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
    val initial = remember(url, id, installed) {
        Artwork.peek(url) ?: if (url == null && installed) Artwork.peekInstalledIcon(id) else null
    }
    var settled by remember(url, id, installed) { mutableStateOf(initial != null || (url == null && !installed)) }
    val bitmap by produceState<Bitmap?>(initial, url, id, installed) {
        if (value == null && url != null) {
            value = try { Artwork.load(url) }
            catch (e: CancellationException) { throw e }
            catch (_: java.io.IOException) { null }
        }
        if (value == null && installed) {
            value = Artwork.loadInstalledIcon(context, id)
        }
        settled = true
    }
    val art = bitmap
    val (start, end) = palette[Math.floorMod(id.hashCode(), palette.size)]
    val boxModifier = when {
        art != null -> Modifier.size(size).clip(RoundedCornerShape(24))
        !settled -> Modifier.size(size).clip(RoundedCornerShape(24)).background(MaterialTheme.colorScheme.surfaceVariant)
        else -> Modifier.size(size).clip(RoundedCornerShape(24))
            .background(Brush.linearGradient(listOf(Color(start), Color(end))))
    }
    Box(boxModifier, contentAlignment = Alignment.Center) {
        if (art != null) {
            Image(art.asImageBitmap(), null, Modifier.size(size), contentScale = ContentScale.Crop)
        } else if (settled) {
            Text(name.take(1).uppercase(), color = Color.White, fontWeight = FontWeight.Bold,
                fontSize = (size.value * 0.43f).sp)
        }
    }
}
