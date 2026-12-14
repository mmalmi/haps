package to.iris.hapstore

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext

private sealed interface StoreRoute {
    data class Listing(val packageId: String, val publisher: String?, val fromInstalled: Boolean) : StoreRoute
    data class Publisher(val pubkey: String) : StoreRoute

    fun encode(): String = when (this) {
        is Listing -> "listing|$packageId|${publisher.orEmpty()}|${if (fromInstalled) 1 else 0}"
        is Publisher -> "publisher|$pubkey"
    }

    companion object {
        fun decode(raw: String): StoreRoute? {
            val parts = raw.split("|")
            return when (parts.firstOrNull()) {
                "listing" -> if (parts.size >= 4) {
                    Listing(parts[1], parts[2].ifEmpty { null }, parts[3] == "1")
                } else null
                "publisher" -> if (parts.size >= 2 && parts[1].isNotEmpty()) Publisher(parts[1]) else null
                else -> null
            }
        }
    }
}

private data class StackFrame(
    val depth: Int,
    val key: String,
    val route: StoreRoute?,
    val parentRoute: StoreRoute?,
)

@OptIn(ExperimentalMaterial3Api::class)
class MainActivity : ComponentActivity() {
    private val packages by lazy { Packages(applicationContext) }
    private val catalog by lazy { Catalog(applicationContext.cacheDir) }
    private var revision by mutableIntStateOf(0)
    private var resumed = false
    private var operation by mutableStateOf("")
    private val remove = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        operation = if (it.resultCode == RESULT_OK) "App uninstalled."
            else "Uninstall canceled."
        revision++
    }
    private val changed = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            revision++
            if (intent.action == Packages.CHANGED) {
                operation = packages.status().orEmpty()
                presentConfirmation()
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        operation = savedInstanceState?.getString("notice") ?: packages.status().orEmpty()
        val own = IntentFilter(Packages.CHANGED)
        if (Build.VERSION.SDK_INT >= 33) registerReceiver(changed, own, RECEIVER_NOT_EXPORTED)
        else registerReceiver(changed, own)
        val system = IntentFilter().apply {
            addAction(Intent.ACTION_PACKAGE_ADDED)
            addAction(Intent.ACTION_PACKAGE_CHANGED)
            addAction(Intent.ACTION_PACKAGE_REPLACED)
            addAction(Intent.ACTION_PACKAGE_REMOVED)
            addDataScheme("package")
        }
        registerReceiver(changed, system)
        setContent {
            val colors = if (isSystemInDarkTheme()) darkColorScheme(primary = Color(0xFFF0AEDF), background = Color(0xFF1C1720),
                    surface = Color(0xFF26212A), secondaryContainer = Color(0xFF483148))
                else lightColorScheme(primary = Color(0xFF803A70), background = Color(0xFFFAF7FA),
                    surface = Color.White, surfaceContainer = Color(0xFFF2EDF2),
                    secondaryContainer = Color(0xFFF4DCED), outlineVariant = Color(0xFFE9E0E8))
            MaterialTheme(colorScheme = colors) { Store() }
        }
    }

    override fun onStart() {
        super.onStart()
        Catalog.resumeTransport()
    }

    override fun onResume() {
        super.onResume()
        resumed = true
        revision++
        presentConfirmation()
    }

    override fun onPause() {
        resumed = false
        super.onPause()
    }

    override fun onStop() {
        if (!isChangingConfigurations) Catalog.pauseTransport()
        super.onStop()
    }

    private fun presentConfirmation() {
        if (resumed) packages.takeConfirmation()?.let { intent ->
            try { startActivity(intent) }
            catch (_: RuntimeException) { operation = "Android couldn’t open the confirmation. Try again." }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("notice", operation)
        super.onSaveInstanceState(outState)
    }

    override fun onDestroy() {
        unregisterReceiver(changed)
        super.onDestroy()
    }

    private fun launchIntentFor(packageId: String): Intent? =
        if (packageId != packageName) packageManager.getLaunchIntentForPackage(packageId) else null

    private fun openInstalledApp(packageId: String) {
        val intent = launchIntentFor(packageId)
        if (intent == null) {
            operation = "This app cannot be opened directly."
            return
        }
        try { startActivity(intent) }
        catch (_: RuntimeException) { operation = "Android couldn’t open this app." }
    }

    @Composable
    private fun Store() {
        var tab by rememberSaveable { mutableIntStateOf(0) }
        var query by rememberSaveable { mutableStateOf("") }
        var stack by rememberSaveable { mutableStateOf(emptyList<String>()) }
        var browseRevision by remember { mutableIntStateOf(0) }
        var rows by remember { mutableStateOf(emptyList<CatalogApp>()) }
        var knownListings by remember { mutableStateOf(emptyMap<String, CatalogApp>()) }
        var choicesCache by remember { mutableStateOf(emptyMap<String, List<StoreChoice>>()) }
        var publisherAppsCache by remember { mutableStateOf(emptyMap<String, List<CatalogApp>>()) }
        var profiles by remember { mutableStateOf(emptyMap<String, PublisherProfile>()) }
        var socials by remember { mutableStateOf(emptyMap<String, SocialStatus>()) }
        var inventory by remember { mutableStateOf(emptyList<DeviceApp>()) }
        var browseState by remember { mutableStateOf("") }
        var inventoryError by remember { mutableStateOf("") }
        var inventoryReady by remember { mutableStateOf(false) }
        var refreshing by remember { mutableStateOf(true) }
        var selfUpdate by remember { mutableStateOf<StoreChoice?>(null) }
        var selfUpdating by remember { mutableStateOf(false) }
        val scope = rememberCoroutineScope()
        val stateHolder = rememberSaveableStateHolder()
        val focusManager = LocalFocusManager.current
        val keyboard = LocalSoftwareKeyboardController.current

        val routes = remember(stack) { stack.mapNotNull(StoreRoute::decode) }
        val installedById = remember(inventory) { inventory.associateBy { it.packageId } }
        val knownIconsById = remember(knownListings) {
            knownListings.values.mapNotNull { app -> app.icon?.let { app.packageId to it } }.toMap()
        }

        fun listingKey(packageId: String, publisher: String?) = "${publisher.orEmpty()}/$packageId"

        fun push(route: StoreRoute) {
            val encoded = route.encode()
            if (stack.lastOrNull() != encoded) stack = stack + encoded
        }

        fun pop() {
            if (stack.isNotEmpty()) {
                val removedKey = "${stack.size}:${stack.last()}"
                stack = stack.dropLast(1)
                stateHolder.removeState(removedKey)
            }
        }

        fun openListing(app: CatalogApp, fromInstalled: Boolean = false) {
            knownListings = knownListings + (listingKey(app.packageId, app.publisher) to app)
            push(StoreRoute.Listing(app.packageId, app.publisher, fromInstalled))
        }

        fun openPublisher(pubkey: String) {
            push(StoreRoute.Publisher(pubkey))
        }

        fun triggerRefresh() {
            catalog.clearCaches()
            revision++
            browseRevision++
        }

        LaunchedEffect(operation) {
            if (operation == Packages.INSTALLED || operation == Packages.UPDATED_SELF) {
                val shown = operation
                delay(3_000)
                packages.dismissStatus(shown)
                if (operation == shown) operation = ""
            }
        }
        LaunchedEffect(revision) {
            try {
                inventory = withContext(Dispatchers.IO) { packages.installed() }
                inventoryReady = true
                inventoryError = ""
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { inventoryError = "Iris App Store couldn’t read the installed apps."; inventoryReady = false }
        }
        LaunchedEffect(inventoryReady, browseRevision) {
            if (!inventoryReady || BuildConfig.SELF_PUBLISHER.isEmpty()) return@LaunchedEffect
            val selfDevice = installedById[packageName] ?: return@LaunchedEffect
            try {
                val found = catalog.checkSelfUpdate(
                    packageId = packageName,
                    publisher = BuildConfig.SELF_PUBLISHER,
                    installedVersionCode = selfDevice.versionCode,
                    installedCertificates = selfDevice.certificates,
                )
                val apk = found?.release?.apk
                val eligible = apk != null && withContext(Dispatchers.IO) {
                    packages.blockReason(apk, reviewed = selfDevice) == null
                }
                if (found != null && eligible) {
                    selfUpdate = found
                    val key = "$packageName|${BuildConfig.SELF_PUBLISHER}"
                    choicesCache = choicesCache + (key to listOf(found))
                    knownListings = knownListings + (listingKey(found.app.packageId, found.app.publisher) to found.app)
                } else {
                    selfUpdate = null
                }
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) { /* Quiet background self-update check. */ }
        }
        // Only reload Browse when the search query or an explicit refresh changes —
        // never when popping back from a card or switching tabs.
        LaunchedEffect(query, browseRevision) {
            refreshing = true
            browseState = ""
            try {
                if (query.isNotBlank()) delay(300)
                val loaded = runInterruptible(Dispatchers.IO) { catalog.browse(query.trim()) }
                rows = loaded
                knownListings = knownListings + loaded.associateBy { listingKey(it.packageId, it.publisher) }
                if (loaded.isEmpty()) browseState = "No matching apps."
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) {
                if (rows.isEmpty()) browseState = "Iris App Store couldn’t load apps. Try again."
            } finally { refreshing = false }
        }
        LaunchedEffect(rows, browseRevision) {
            val pubkeys = rows.map { it.publisher }.toSet()
            if (pubkeys.isEmpty()) return@LaunchedEffect
            val profilesJob = async {
                try { runInterruptible(Dispatchers.IO) { catalog.profiles(pubkeys) } }
                catch (e: CancellationException) { throw e }
                catch (_: Exception) { emptyMap() }
            }
            val socialJob = async {
                try { runInterruptible(Dispatchers.IO) { catalog.social(pubkeys) } }
                catch (e: CancellationException) { throw e }
                catch (_: Exception) { emptyMap() }
            }
            val loadedProfiles = profilesJob.await()
            if (loadedProfiles.isNotEmpty()) profiles = profiles + loadedProfiles
            val loadedSocial = socialJob.await()
            if (loadedSocial.isNotEmpty()) {
                val merged = socials + loadedSocial
                socials = merged
                if (query.isBlank()) {
                    val reranked = rankBrowseApps(rows, merged)
                    if (reranked != rows) rows = reranked
                }
            }
        }

        val pending = remember(revision) { packages.pendingPackage() }
        val activeFrame = remember(stack, routes) {
            if (stack.isEmpty()) StackFrame(0, "root", null, null)
            else StackFrame(stack.size, "${stack.size}:${stack.last()}", routes.lastOrNull(), routes.dropLast(1).lastOrNull())
        }

        BackHandler(enabled = stack.isNotEmpty()) { pop() }
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Box(Modifier.fillMaxSize().safeDrawingPadding()) {
                AnimatedContent(
                    targetState = activeFrame,
                    contentKey = { it.key },
                    label = "store-card-stack",
                    transitionSpec = {
                        when {
                            targetState.depth > initialState.depth -> {
                                (slideInHorizontally(tween(240)) { it } + fadeIn(tween(180)))
                                    .togetherWith(slideOutHorizontally(tween(240)) { -it / 4 } + fadeOut(tween(240), targetAlpha = 0.85f))
                                    .apply { targetContentZIndex = targetState.depth.toFloat() }
                            }
                            targetState.depth < initialState.depth -> {
                                (slideInHorizontally(tween(240)) { -it / 4 } + fadeIn(tween(240), initialAlpha = 0.85f))
                                    .togetherWith(slideOutHorizontally(tween(240)) { it } + fadeOut(tween(180)))
                                    .apply { targetContentZIndex = targetState.depth.toFloat() }
                            }
                            else -> fadeIn(tween(150)).togetherWith(fadeOut(tween(150)))
                        }
                    },
                ) { frame ->
                    stateHolder.SaveableStateProvider(frame.key) {
                        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
                            Column(Modifier.fillMaxSize().padding(horizontal = 18.dp)) {
                                Row(Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                    if (frame.route == null) {
                                        Image(painterResource(R.drawable.hapstore), null, Modifier.size(36.dp))
                                        Spacer(Modifier.width(10.dp))
                                        Text("Iris App Store", Modifier.weight(1f), style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
                                    } else {
                                        IconButton(onClick = { pop() }) { Glyph(R.drawable.ic_back, "Back") }
                                        val headerTitle = when (frame.route) {
                                            is StoreRoute.Publisher -> "Publisher"
                                            is StoreRoute.Listing -> when (frame.parentRoute) {
                                                is StoreRoute.Publisher -> "Publisher"
                                                else -> if (tab == 0) "Browse" else "Installed"
                                            }
                                        }
                                        Text(headerTitle, Modifier.weight(1f),
                                            style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                                    }
                                    FilledTonalIconButton(onClick = ::triggerRefresh) {
                                        if (frame.route == null && tab == 0 && refreshing && rows.isNotEmpty()) {
                                            CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                                        } else {
                                            Glyph(R.drawable.ic_refresh, "Refresh")
                                        }
                                    }
                                }
                                if (operation.isNotEmpty()) {
                                    Surface(
                                        modifier = Modifier.padding(bottom = 8.dp),
                                        color = MaterialTheme.colorScheme.secondaryContainer,
                                        shape = MaterialTheme.shapes.medium,
                                    ) {
                                        Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                                            Text(operation, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                                            TextButton(onClick = { packages.dismissStatus(operation); operation = "" }) { Text("Dismiss") }
                                        }
                                    }
                                }
                                if (pending != null) {
                                    Row(Modifier.padding(bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                                        Text("Waiting for installation", Modifier.weight(1f))
                                        TextButton(onClick = {
                                            scope.launch {
                                                try { withContext(Dispatchers.IO) { packages.cancelPending() } }
                                                catch (_: Exception) { operation = "The request could not be canceled. Try again." }
                                                revision++
                                            }
                                        }) { Text("Cancel request") }
                                    }
                                }
                                if (inventoryError.isNotEmpty()) Text(inventoryError, color = MaterialTheme.colorScheme.error)
                                val activeSelfUpdate = selfUpdate?.takeIf { choice ->
                                    val selfDevice = installedById[packageName]
                                    val apk = choice.release?.apk
                                    frame.route == null && selfDevice != null && apk != null && apk.versionCode > selfDevice.versionCode
                                }
                                if (activeSelfUpdate != null) {
                                    val updateApk = activeSelfUpdate.release!!.apk
                                    val selfDevice = installedById[packageName]
                                    Surface(
                                        modifier = Modifier.fillMaxWidth().padding(bottom = 10.dp)
                                            .clip(MaterialTheme.shapes.large)
                                            .clickable { openListing(activeSelfUpdate.app, fromInstalled = true) },
                                        color = MaterialTheme.colorScheme.secondaryContainer,
                                        shape = MaterialTheme.shapes.large,
                                    ) {
                                        Row(
                                            Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 10.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                                        ) {
                                            Column(Modifier.weight(1f)) {
                                                Text(
                                                    "Iris App Store ${updateApk.version} available",
                                                    style = MaterialTheme.typography.titleSmall,
                                                    fontWeight = FontWeight.SemiBold,
                                                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                                                )
                                                Text(
                                                    "Tap to review or update now",
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSecondaryContainer.copy(alpha = 0.8f),
                                                )
                                            }
                                            Button(
                                                enabled = !selfUpdating && pending == null,
                                                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
                                                modifier = Modifier.height(36.dp),
                                                onClick = {
                                                    if (!packageManager.canRequestPackageInstalls()) {
                                                        operation = "Allow installs from Iris App Store in Android settings, then return and tap again."
                                                        try { startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))) }
                                                        catch (_: RuntimeException) { operation = "Android couldn’t open install settings." }
                                                        return@Button
                                                    }
                                                    scope.launch {
                                                        selfUpdating = true
                                                        operation = "Checking the download…"
                                                        try { withContext(Dispatchers.IO) { packages.install(updateApk, reviewed = selfDevice, adoptExternal = false) } }
                                                        catch (e: CancellationException) { throw e }
                                                        catch (e: Exception) { operation = e.readable() }
                                                        finally { selfUpdating = false; revision++ }
                                                    }
                                                },
                                            ) { Text("Update") }
                                        }
                                    }
                                }

                                when (val route = frame.route) {
                                    is StoreRoute.Listing -> {
                                        val app = knownListings[listingKey(route.packageId, route.publisher)]
                                            ?: rows.find { it.packageId == route.packageId && it.publisher == route.publisher }
                                            ?: knownListings.values.firstOrNull { it.packageId == route.packageId }
                                        val device = installedById[route.packageId]
                                        val externalLookup = device != null && device.publisher == null
                                        val owner = if (externalLookup) null else route.publisher ?: device?.publisher
                                        val cacheKey = "${route.packageId}|${owner.orEmpty()}"
                                        Detail(
                                            id = route.packageId,
                                            publisher = route.publisher,
                                            listing = app,
                                            device = device,
                                            inventoryReady = inventoryReady,
                                            pending = pending,
                                            refresh = browseRevision,
                                            fromInstalled = route.fromInstalled,
                                            cachedChoices = choicesCache[cacheKey],
                                            cachedProfiles = profiles,
                                            cachedSocials = socials,
                                            onChoicesLoaded = { key, loaded ->
                                                choicesCache = choicesCache + (key to loaded)
                                                val loadedListings = loaded.associate { listingKey(it.app.packageId, it.app.publisher) to it.app }
                                                if (loadedListings.isNotEmpty()) knownListings = knownListings + loadedListings
                                            },
                                            onMetadata = { loadedProfiles, loadedSocials ->
                                                if (loadedProfiles.isNotEmpty()) profiles = profiles + loadedProfiles
                                                if (loadedSocials.isNotEmpty()) socials = socials + loadedSocials
                                            },
                                            onOpenPublisher = ::openPublisher,
                                        )
                                    }
                                    is StoreRoute.Publisher -> {
                                        PublisherScreen(
                                            pubkey = route.pubkey,
                                            refresh = browseRevision,
                                            initialProfile = profiles[route.pubkey],
                                            initialSocial = socials[route.pubkey],
                                            cachedApps = publisherAppsCache[route.pubkey],
                                            installedIds = installedById.keys,
                                            onAppsLoaded = { loaded ->
                                                publisherAppsCache = publisherAppsCache + (route.pubkey to loaded)
                                                if (loaded.isNotEmpty()) {
                                                    knownListings = knownListings + loaded.associateBy { listingKey(it.packageId, it.publisher) }
                                                }
                                            },
                                            onMetadata = { profile, social ->
                                                if (profile != null) profiles = profiles + (route.pubkey to profile)
                                                if (social != null) socials = socials + (route.pubkey to social)
                                            },
                                            onOpenApp = { openListing(it, fromInstalled = false) },
                                        )
                                    }
                                    null -> {
                                        Column(Modifier.fillMaxWidth().weight(1f)) {
                                            if (tab == 0) {
                                                OutlinedTextField(query, { query = it.take(160) }, Modifier.fillMaxWidth().padding(bottom = 14.dp),
                                                    placeholder = { Text("Search apps") }, leadingIcon = { Glyph(R.drawable.ic_search, null) },
                                                    shape = RoundedCornerShape(18.dp), singleLine = true,
                                                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                                                    keyboardActions = KeyboardActions(onSearch = { focusManager.clearFocus(); keyboard?.hide() }),
                                                    colors = OutlinedTextFieldDefaults.colors(unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                                                        unfocusedContainerColor = MaterialTheme.colorScheme.surface))
                                                if (refreshing && rows.isEmpty()) {
                                                    Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.Center) {
                                                        CircularProgressIndicator()
                                                    }
                                                } else {
                                                    if (browseState.isNotEmpty() && rows.isEmpty()) Text(browseState)
                                                    LazyColumn(contentPadding = PaddingValues(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                                                        if (query.isBlank() && rows.isNotEmpty()) item(key = "spotlight") {
                                                            val first = rows.first()
                                                            val isInstalled = installedById.containsKey(first.packageId)
                                                            val canOpen = isInstalled && launchIntentFor(first.packageId) != null
                                                            CatalogHighlight(
                                                                app = first,
                                                                profile = profiles[first.publisher],
                                                                social = socials[first.publisher],
                                                                installed = isInstalled,
                                                                onOpen = if (canOpen) { { openInstalledApp(first.packageId) } } else null,
                                                                onOpenPublisher = { openPublisher(first.publisher) },
                                                            ) { openListing(first, fromInstalled = false) }
                                                        }
                                                        val rest = if (query.isBlank()) rows.drop(1) else rows
                                                        items(rest, key = { it.publisher + "/" + it.packageId }) { row ->
                                                            val isInstalled = installedById.containsKey(row.packageId)
                                                            val canOpen = isInstalled && launchIntentFor(row.packageId) != null
                                                            StoreRow(
                                                                title = row.name,
                                                                id = row.packageId,
                                                                detail = row.summary,
                                                                icon = row.icon,
                                                                installed = isInstalled,
                                                                showInstalledBadge = isInstalled,
                                                                onOpen = if (canOpen) { { openInstalledApp(row.packageId) } } else null,
                                                                publisher = row.publisher,
                                                                profile = profiles[row.publisher],
                                                                social = socials[row.publisher],
                                                                onPublisherClick = { openPublisher(row.publisher) },
                                                            ) { openListing(row, fromInstalled = false) }
                                                        }
                                                    }
                                                }
                                            } else {
                                                Text("Installed", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
                                                Text("Apps installed on this device", Modifier.padding(top = 2.dp, bottom = 14.dp),
                                                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                                if (inventoryReady && inventory.isEmpty()) Text("No installed apps.")
                                                LazyColumn(contentPadding = PaddingValues(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                                                    items(inventory, key = { it.packageId }) { row ->
                                                        val canOpen = launchIntentFor(row.packageId) != null
                                                        StoreRow(
                                                            title = row.label,
                                                            id = row.packageId,
                                                            detail = "${row.version.displayText(row.packageId) ?: "Unknown version"} · " +
                                                                if (row.publisher != null) "Managed by Iris App Store" else "Installed outside Iris App Store",
                                                            icon = knownIconsById[row.packageId],
                                                            installed = true,
                                                            onOpen = if (canOpen) { { openInstalledApp(row.packageId) } } else null,
                                                        ) {
                                                            push(StoreRoute.Listing(row.packageId, row.publisher, fromInstalled = true))
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        NavigationBar(containerColor = MaterialTheme.colorScheme.background, tonalElevation = 0.dp,
                                            windowInsets = WindowInsets(0)) {
                                            listOf("Browse" to R.drawable.ic_browse, "Installed" to R.drawable.ic_installed).forEachIndexed { index, (label, icon) ->
                                                NavigationBarItem(selected = index == tab, onClick = { tab = index },
                                                    icon = { Glyph(icon, null) }, label = { Text(label) })
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun PublisherScreen(
        pubkey: String,
        refresh: Int,
        initialProfile: PublisherProfile?,
        initialSocial: SocialStatus?,
        cachedApps: List<CatalogApp>?,
        installedIds: Set<String>,
        onAppsLoaded: (List<CatalogApp>) -> Unit,
        onMetadata: (PublisherProfile?, SocialStatus?) -> Unit,
        onOpenApp: (CatalogApp) -> Unit,
    ) {
        var profile by remember(pubkey) { mutableStateOf(initialProfile) }
        var social by remember(pubkey) { mutableStateOf(initialSocial) }
        var apps by remember(pubkey) { mutableStateOf(cachedApps ?: emptyList()) }
        var loading by remember(pubkey) { mutableStateOf(cachedApps == null) }
        var error by remember(pubkey) { mutableStateOf("") }

        LaunchedEffect(pubkey, refresh) {
            if (apps.isEmpty()) loading = true
            error = ""
            try {
                val profileJob = async {
                    try { runInterruptible(Dispatchers.IO) { catalog.profiles(setOf(pubkey))[pubkey] } }
                    catch (e: CancellationException) { throw e }
                    catch (_: Exception) { null }
                }
                val socialJob = async {
                    try { runInterruptible(Dispatchers.IO) { catalog.social(setOf(pubkey))[pubkey] } }
                    catch (e: CancellationException) { throw e }
                    catch (_: Exception) { null }
                }
                val appsJob = async { runInterruptible(Dispatchers.IO) { catalog.byPublisher(pubkey) } }
                val loadedProfile = profileJob.await()
                val loadedSocial = socialJob.await()
                if (loadedProfile != null) profile = loadedProfile
                if (loadedSocial != null) social = loadedSocial
                onMetadata(loadedProfile, loadedSocial)
                val loadedApps = appsJob.await()
                apps = loadedApps
                onAppsLoaded(loadedApps)
            } catch (e: CancellationException) { throw e }
            catch (_: Exception) {
                if (apps.isEmpty()) error = "Iris App Store couldn’t load apps for this publisher. Try again."
            } finally { loading = false }
        }

        val displayName = profile?.name ?: "Publisher name unavailable"
        val relation = socialRelationCaption(social)

        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            contentPadding = PaddingValues(vertical = 12.dp),
        ) {
            item(key = "header") {
                Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
                    Column(Modifier.fillMaxWidth().padding(18.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                            PublisherAvatar(
                                pubkey = pubkey,
                                name = profile?.name,
                                picture = profile?.picture,
                                size = 64.dp,
                                social = social,
                                ringColor = MaterialTheme.colorScheme.surface,
                            )
                            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                Text(displayName, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                                if (relation != null) {
                                    Text(
                                        relation,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = if (social?.muted == true) MaterialTheme.colorScheme.error
                                        else MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                        if (pubkey == Catalog.INDEXER) {
                            Text(
                                "Catalog indexer — signs Android listings mirrored from upstream repositories when developers have not claimed them directly.",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (!profile?.about.isNullOrBlank()) {
                            Text(profile!!.about!!, style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                }
            }
            item(key = "apps-title") {
                Text(
                    if (apps.isNotEmpty()) "Apps (${apps.size})" else "Apps",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
            }
            if (loading && apps.isEmpty()) {
                item(key = "loading") {
                    Box(Modifier.fillMaxWidth().padding(vertical = 24.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(Modifier.size(28.dp), strokeWidth = 2.5.dp)
                    }
                }
            }
            if (error.isNotEmpty()) item(key = "error") { Text(error) }
            if (!loading && error.isEmpty() && apps.isEmpty()) {
                item(key = "empty") {
                    Text(
                        "No compatible Android apps from this publisher were found.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            items(apps, key = { it.publisher + "/" + it.packageId }) { app ->
                val isInstalled = installedIds.contains(app.packageId)
                val canOpen = isInstalled && launchIntentFor(app.packageId) != null
                StoreRow(
                    title = app.name,
                    id = app.packageId,
                    detail = app.summary,
                    icon = app.icon,
                    installed = isInstalled,
                    showInstalledBadge = isInstalled,
                    onOpen = if (canOpen) { { openInstalledApp(app.packageId) } } else null,
                ) { onOpenApp(app) }
            }
        }
    }

    @Composable
    private fun Detail(
        id: String,
        publisher: String?,
        listing: CatalogApp?,
        device: DeviceApp?,
        inventoryReady: Boolean,
        pending: String?,
        refresh: Int,
        fromInstalled: Boolean,
        cachedChoices: List<StoreChoice>?,
        cachedProfiles: Map<String, PublisherProfile>,
        cachedSocials: Map<String, SocialStatus>,
        onChoicesLoaded: (String, List<StoreChoice>) -> Unit,
        onMetadata: (Map<String, PublisherProfile>, Map<String, SocialStatus>) -> Unit,
        onOpenPublisher: (String) -> Unit,
    ) {
        val scope = rememberCoroutineScope()
        val gone = fromInstalled && inventoryReady && device == null
        // A Browse card doesn't identify an existing installation's publisher. Resolve the same
        // exact app across all publishers before offering to take over its updates.
        val externalLookup = device != null && device.publisher == null
        val owner = if (externalLookup) null else publisher ?: device?.publisher
        val cacheKey = "$id|${owner.orEmpty()}"
        var findUpdates by rememberSaveable { mutableStateOf(!fromInstalled) }
        var chosen by rememberSaveable { mutableStateOf<String?>(null) }
        var choices by remember(cacheKey) { mutableStateOf(cachedChoices ?: emptyList()) }
        var loading by remember(cacheKey) { mutableStateOf(cachedChoices == null && !gone && (owner != null || findUpdates)) }
        var busy by remember { mutableStateOf(false) }
        var error by remember { mutableStateOf("") }

        LaunchedEffect(id, owner, findUpdates, refresh, gone) {
            error = ""
            if (gone || (owner == null && !findUpdates)) {
                loading = false
                return@LaunchedEffect
            }
            if (choices.isEmpty()) loading = true
            try {
                val loaded = catalog.choices(id, owner, listing?.takeIf { it.publisher == owner })
                choices = loaded
                onChoicesLoaded(cacheKey, loaded)
                onMetadata(
                    loaded.mapNotNull { c -> c.profile?.let { c.app.publisher to it } }.toMap(),
                    loaded.mapNotNull { c -> c.social?.let { c.app.publisher to it } }.toMap(),
                )
                if (loaded.isEmpty()) error = "No update found for this app."
            } catch (e: CancellationException) { throw e }
            catch (_: PublisherLookupLimit) { error = "Iris App Store can’t tell which publisher to use for this update." }
            catch (_: Exception) {
                if (choices.isEmpty()) error = "Iris App Store couldn’t look up this app. Try again."
            } finally { loading = false }
        }

        // When looking up a previously unmanaged installation, only present alternatives that
        // match its current Android signer. A name from a listing cannot authorize adoption.
        val candidates = if (externalLookup) choices.filter { option ->
            option.release?.apk?.let { it.certificates == device!!.certificates && it.versionCode >= device.versionCode } == true
        } else choices
        val multiple = candidates.size > 1
        val groups = candidates.groupBy { it.visibleIdentity }
        val selection = if (multiple) candidates.firstOrNull {
            it.app.publisher == chosen && groups[it.visibleIdentity]?.size == 1
        } else candidates.singleOrNull()
        val app = selection?.app ?: listing
        val title = (app?.name ?: device?.label).friendlyName(id)
        val apk = selection?.release?.apk
        val current = apk != null && device != null && device.versionCode == apk.versionCode &&
            device.certificates == apk.certificates && (device.publisher == null || device.publisher == apk.publisher)
        val activePublisher = selection?.app?.publisher ?: app?.publisher ?: owner
        val activeProfile = selection?.profile ?: activePublisher?.let { cachedProfiles[it] }
        val activeSocial = selection?.social ?: activePublisher?.let { cachedSocials[it] }
        val canOpen = remember(id, device) { device != null && launchIntentFor(id) != null }

        var checked by remember(apk, device, revision) { mutableStateOf(false) }
        var blocked by remember(apk, device, revision) { mutableStateOf<String?>(null) }
        LaunchedEffect(apk, device, revision) {
            if (apk != null && !current) {
                try { blocked = withContext(Dispatchers.IO) { packages.blockReason(apk, reviewed = device) } }
                catch (e: CancellationException) { throw e }
                catch (_: Exception) { blocked = "Iris App Store couldn’t check the installed app." }
                checked = true
            }
        }
        val needsConsent = apk != null && device != null && device.publisher == null
        var reviewing by remember(apk, device) { mutableStateOf(false) }
        fun install(adopt: Boolean) {
            val release = apk ?: return
            reviewing = false
            if (!packageManager.canRequestPackageInstalls()) {
                operation = "Allow installs from Iris App Store in Android settings, then return and tap again."
                try { startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))) }
                catch (_: RuntimeException) { operation = "Android couldn’t open install settings." }
                return
            }
            scope.launch {
                busy = true
                operation = "Checking the download…"
                try { withContext(Dispatchers.IO) { packages.install(release, reviewed = device, adoptExternal = adopt) } }
                catch (e: CancellationException) { throw e }
                catch (e: Exception) { operation = e.readable() }
                finally { busy = false; revision++ }
            }
        }

        if (reviewing && selection != null && needsConsent) {
            AlertDialog(onDismissRequest = { reviewing = false },
                title = { Text("Manage updates with Iris App Store?") },
                text = { Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Update $title to ${apk?.version} and use this publisher for future updates in Iris App Store.")
                    Text(selection.label, style = MaterialTheme.typography.titleSmall)
                    Text("Android will ask you to confirm.")
                } },
                confirmButton = { TextButton(onClick = { install(true) }) { Text("Update and manage") } },
                dismissButton = { TextButton(onClick = { reviewing = false }) { Text("Cancel") } })
        }

        LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(vertical = 12.dp)) {
            item(key = "header") {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    AppIcon(title, id, app?.icon, 76.dp, installed = device != null)
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                        if (activePublisher != null && !(multiple && selection == null)) {
                            PublisherChip(
                                pubkey = activePublisher,
                                profile = activeProfile,
                                social = activeSocial,
                                avatarSize = 22.dp,
                                ringColor = MaterialTheme.colorScheme.background,
                                onClick = { onOpenPublisher(activePublisher) },
                            )
                        }
                    }
                }
            }
            if (!app?.summary.isNullOrBlank()) item(key = "summary") { Text(app!!.summary, style = MaterialTheme.typography.bodyLarge) }
            // Keep a constant 48dp primary action bar across loading, install, update, open, and uninstall states.
            item(key = "actions") {
                if (gone) {
                    Box(Modifier.fillMaxWidth().height(48.dp), contentAlignment = Alignment.CenterStart) {
                        Text("This app is no longer installed.", style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                } else if (device != null) {
                    val hasUpdate = apk != null && !current && blocked == null
                    val needManualCheck = externalLookup && !findUpdates
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        if (device.canRemove) {
                            OutlinedButton(
                                modifier = Modifier.weight(1f).height(48.dp),
                                enabled = pending == null && !busy,
                                onClick = {
                                    try { remove.launch(packages.uninstallIntent(id)) }
                                    catch (_: RuntimeException) { operation = "Android couldn’t open uninstall for this app." }
                                },
                            ) { Text("Uninstall") }
                        }
                        when {
                            hasUpdate -> {
                                Button(
                                    modifier = Modifier.weight(1f).height(48.dp),
                                    enabled = inventoryReady && checked && !busy && pending == null,
                                    onClick = { if (needsConsent) reviewing = true else install(false) },
                                ) { Text(if (needsConsent) "Review update" else "Update") }
                            }
                            canOpen -> {
                                Button(
                                    modifier = Modifier.weight(1f).height(48.dp),
                                    enabled = !busy,
                                    onClick = { openInstalledApp(id) },
                                ) { Text("Open") }
                            }
                            needManualCheck -> {
                                FilledTonalButton(
                                    modifier = Modifier.weight(1f).height(48.dp),
                                    onClick = { findUpdates = true },
                                ) { Text("Find updates") }
                            }
                            !device.canRemove -> {
                                FilledTonalButton(
                                    modifier = Modifier.fillMaxWidth().height(48.dp),
                                    enabled = false,
                                    onClick = {},
                                ) { Text(if (current) "Up to date" else "Installed") }
                            }
                        }
                    }
                } else {
                    when {
                        apk != null && blocked == null -> {
                            Button(
                                modifier = Modifier.fillMaxWidth().height(48.dp),
                                enabled = inventoryReady && checked && !busy && pending == null,
                                onClick = { install(false) },
                            ) { Text("Install") }
                        }
                        loading -> {
                            FilledTonalButton(
                                modifier = Modifier.fillMaxWidth().height(48.dp),
                                enabled = false,
                                onClick = {},
                            ) {
                                CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp)
                                Spacer(Modifier.width(10.dp))
                                Text("Checking release…")
                            }
                        }
                        else -> {
                            FilledTonalButton(
                                modifier = Modifier.fillMaxWidth().height(48.dp),
                                enabled = false,
                                onClick = {},
                            ) { Text("Unavailable") }
                        }
                    }
                }
            }
            if (!gone && blocked != null) item(key = "blocked") {
                Text(blocked!!, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            if (device != null && canOpen && externalLookup && !findUpdates) item(key = "find-updates") {
                FilledTonalButton(
                    modifier = Modifier.fillMaxWidth(),
                    onClick = { findUpdates = true },
                ) { Text("Find updates") }
            }
            if (error.isNotEmpty()) item(key = "error") { Text(error) }
            if (externalLookup && choices.isNotEmpty() && candidates.isEmpty()) item(key = "no-match") {
                Text("No matching update was found for the installed version.")
            }
            if (multiple && selection == null) {
                item(key = "choose-title") { Text("Choose a publisher", style = MaterialTheme.typography.titleMedium) }
                if (groups.any { it.value.size > 1 }) item(key = "ambiguous") { Text("Iris App Store can’t tell which publisher to use for this update.") }
                items(candidates.filter { groups[it.visibleIdentity]?.size == 1 }, key = { it.app.publisher }) { option ->
                    OutlinedCard(onClick = { chosen = option.app.publisher }, modifier = Modifier.fillMaxWidth()) {
                        Row(
                            Modifier.padding(14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            PublisherAvatar(
                                pubkey = option.app.publisher,
                                name = option.profile?.name,
                                picture = option.profile?.picture,
                                size = 38.dp,
                                social = option.social,
                                ringColor = MaterialTheme.colorScheme.surface,
                            )
                            Column(Modifier.weight(1f)) {
                                Text(option.app.name.friendlyName(id), fontWeight = FontWeight.SemiBold)
                                Text(option.label)
                                Text("Version ${option.release?.apk?.version}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
            if (multiple && selection != null) item(key = "other-publishers") {
                TextButton(onClick = { chosen = null }) { Text("Other publishers") }
            }
            app?.images?.takeIf { it.isNotEmpty() }?.let { images -> item(key = "screenshots") { ListingScreenshots(title, images) } }
            if (activePublisher != null && !(multiple && selection == null)) item(key = "publisher") {
                PublisherCard(
                    pubkey = activePublisher,
                    profile = activeProfile,
                    social = activeSocial,
                    onClick = { onOpenPublisher(activePublisher) },
                )
            }
            val fullDescription = app?.description?.takeIf {
                it.isNotBlank() && it != app.summary && !app.summary.startsWith(it.take(120))
            }
            if (fullDescription != null) item(key = "about") {
                Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
                    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text("About", style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text(fullDescription, style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurface)
                    }
                }
            }
            if (device != null) item(key = "installed-info") {
                Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
                    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(
                                "Installed · ${device.version.displayText(id) ?: "Unknown version"}",
                                modifier = Modifier.weight(1f),
                                style = MaterialTheme.typography.titleMedium,
                                fontWeight = FontWeight.SemiBold,
                            )
                            if (current && device.canRemove) {
                                Text("Up to date", style = MaterialTheme.typography.labelMedium,
                                    color = MaterialTheme.colorScheme.primary)
                            }
                        }
                        Text(
                            if (device.publisher != null) "Managed by Iris App Store" else "Installed outside Iris App Store",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        if (device.publisher == null && device.installerPackage == "dev.zapstore.app") {
                            Text("Installed with Zapstore", style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
            if (selection != null) item(key = "available-info") {
                val release = selection.release
                if (release == null) Text("No compatible version is available for this device.")
                else if (!current) {
                    InfoCard("Available · ${release.apk.version}", if (release.releaseSigner != selection.app.publisher)
                        "Distributed by Zapstore" else "From the publisher")
                }
                if (release != null) Text("Independent review not checked",
                    Modifier.padding(top = 6.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
        }
    }
}

private fun Exception.readable(): String =
    ((this as? InstallProblem) ?: (cause as? InstallProblem))?.message
        ?: "Iris App Store couldn’t complete the installation. Try again."

private fun String?.friendlyName(packageId: String): String =
    displayText(packageId) ?: "Android app"

@Composable
private fun Glyph(resource: Int, label: String?) = Icon(painterResource(resource), label, Modifier.size(22.dp))

@Composable
private fun InfoCard(title: String, subtitle: String) {
    Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
        Column(Modifier.fillMaxWidth().padding(16.dp)) {
            Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            Text(subtitle, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun PublisherCard(
    pubkey: String,
    profile: PublisherProfile?,
    social: SocialStatus?,
    onClick: () -> Unit,
) {
    val section = if (pubkey == Catalog.INDEXER) "Listing signer · Catalog indexer" else "Publisher"
    val name = profile?.name ?: "Publisher name unavailable"
    val relation = socialRelationCaption(social)
    Surface(
        modifier = Modifier.fillMaxWidth().clip(MaterialTheme.shapes.large)
            .clickable(onClickLabel = "Open publisher profile", onClick = onClick),
        shape = MaterialTheme.shapes.large,
        color = MaterialTheme.colorScheme.surface,
    ) {
        Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(section, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PublisherAvatar(
                    pubkey = pubkey,
                    name = profile?.name,
                    picture = profile?.picture,
                    size = 42.dp,
                    social = social,
                    ringColor = MaterialTheme.colorScheme.surface,
                )
                Column(Modifier.weight(1f)) {
                    Text(name, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold,
                        maxLines = 1, overflow = TextOverflow.Ellipsis)
                    if (relation != null) {
                        Text(
                            relation,
                            style = MaterialTheme.typography.bodySmall,
                            color = if (social?.muted == true) MaterialTheme.colorScheme.error
                            else MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
                Glyph(R.drawable.ic_forward, "View publisher")
            }
        }
    }
}

@Composable
private fun InstalledPill(
    containerColor: Color = MaterialTheme.colorScheme.secondaryContainer,
    contentColor: Color = MaterialTheme.colorScheme.onSecondaryContainer,
) {
    Surface(shape = RoundedCornerShape(999.dp), color = containerColor) {
        Text(
            "Installed",
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
            style = MaterialTheme.typography.labelSmall,
            fontWeight = FontWeight.SemiBold,
            color = contentColor,
        )
    }
}

@Composable
private fun CatalogHighlight(
    app: CatalogApp,
    profile: PublisherProfile?,
    social: SocialStatus?,
    installed: Boolean = false,
    onOpen: (() -> Unit)? = null,
    onOpenPublisher: () -> Unit,
    click: () -> Unit,
) {
    val ink = Color(0xFF34243E)
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp))
        .background(Brush.linearGradient(listOf(Color(0xFFEDC4DD), Color(0xFFD8CFEF), Color(0xFFC5DBE8))))
        .clickable(onClick = click).padding(20.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            AppIcon(app.name, app.packageId, app.icon, 62.dp, installed = installed)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(app.name.friendlyName(app.packageId), Modifier.weight(1f, fill = false), color = ink,
                        style = MaterialTheme.typography.headlineSmall,
                        fontWeight = FontWeight.Bold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    if (installed) {
                        InstalledPill(containerColor = ink.copy(alpha = 0.14f), contentColor = ink)
                    }
                }
                PublisherChip(
                    pubkey = app.publisher,
                    profile = profile,
                    social = social,
                    avatarSize = 22.dp,
                    textColor = ink.copy(alpha = 0.85f),
                    ringColor = Color(0xFFDFCBE7),
                    onClick = onOpenPublisher,
                )
            }
            if (onOpen != null) {
                FilledTonalButton(
                    onClick = onOpen,
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
                    modifier = Modifier.height(34.dp),
                    colors = ButtonDefaults.filledTonalButtonColors(
                        containerColor = ink.copy(alpha = 0.14f),
                        contentColor = ink,
                    ),
                ) { Text("Open", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold) }
            }
        }
        if (app.summary.isNotBlank()) Text(app.summary, Modifier.padding(top = 14.dp), maxLines = 3,
            overflow = TextOverflow.Ellipsis, color = ink, style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable
private fun StoreRow(
    title: String,
    id: String,
    detail: String,
    icon: String?,
    installed: Boolean = false,
    showInstalledBadge: Boolean = false,
    onOpen: (() -> Unit)? = null,
    publisher: String? = null,
    profile: PublisherProfile? = null,
    social: SocialStatus? = null,
    onPublisherClick: (() -> Unit)? = null,
    click: () -> Unit,
) {
    Surface(Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
        Row(Modifier.clickable(onClick = click).padding(horizontal = 12.dp, vertical = 13.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            AppIcon(title, id, icon, 52.dp, installed)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(title.friendlyName(id), Modifier.weight(1f, fill = false),
                        style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold, maxLines = 1,
                        overflow = TextOverflow.Ellipsis)
                    if (showInstalledBadge) {
                        InstalledPill()
                    }
                }
                if (detail.isNotBlank()) Text(detail, maxLines = 2, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (publisher != null) {
                    PublisherChip(
                        pubkey = publisher,
                        profile = profile,
                        social = social,
                        avatarSize = 18.dp,
                        onClick = onPublisherClick,
                    )
                }
            }
            if (onOpen != null) {
                FilledTonalButton(
                    onClick = onOpen,
                    contentPadding = PaddingValues(horizontal = 14.dp, vertical = 0.dp),
                    modifier = Modifier.height(34.dp),
                ) { Text("Open", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold) }
            } else {
                Glyph(R.drawable.ic_forward, null)
            }
        }
    }
}
