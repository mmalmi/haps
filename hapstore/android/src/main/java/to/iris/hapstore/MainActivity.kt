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
import androidx.activity.enableEdgeToEdge
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext

@OptIn(ExperimentalMaterial3Api::class)
class MainActivity : ComponentActivity() {
    private val packages by lazy { Packages(applicationContext) }
    private val catalog by lazy { Catalog() }
    private var revision by mutableIntStateOf(0)
    private var resumed = false
    private var operation by mutableStateOf("")
    private var removing by mutableStateOf<String?>(null)
    private val remove = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        val id = removing
        operation = if (it.resultCode == RESULT_OK) "Removal completed for ${id ?: "this profile"}."
            else "Removal canceled or declined by Android."
        removing = null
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
        removing = savedInstanceState?.getString("removing")
        operation = savedInstanceState?.getString("operation") ?: packages.status().orEmpty()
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

    private fun presentConfirmation() {
        if (resumed) packages.takeConfirmation()?.let { intent ->
            try { startActivity(intent) }
            catch (e: RuntimeException) { operation = e.localizedMessage ?: "Android confirmation unavailable." }
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        outState.putString("removing", removing)
        outState.putString("operation", operation)
        super.onSaveInstanceState(outState)
    }

    override fun onDestroy() {
        unregisterReceiver(changed)
        super.onDestroy()
    }

    @Composable
    private fun Store() {
        var tab by rememberSaveable { mutableIntStateOf(0) }
        var query by rememberSaveable { mutableStateOf("") }
        var selected by rememberSaveable { mutableStateOf<String?>(null) }
        var publisher by rememberSaveable { mutableStateOf<String?>(null) }
        var browseRevision by remember { mutableIntStateOf(0) }
        var rows by remember { mutableStateOf(emptyList<CatalogApp>()) }
        var inventory by remember { mutableStateOf(emptyList<DeviceApp>()) }
        var browseState by remember { mutableStateOf("") }
        var inventoryError by remember { mutableStateOf("") }
        var inventoryReady by remember { mutableStateOf(false) }
        var refreshing by remember { mutableStateOf(false) }
        val scope = rememberCoroutineScope()

        LaunchedEffect(revision) {
            try {
                inventory = withContext(Dispatchers.IO) { packages.installed() }
                inventoryReady = true
                inventoryError = ""
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { inventoryError = e.readable(); inventoryReady = false }
        }
        LaunchedEffect(query, browseRevision, tab, selected) {
            if (tab != 0 || selected != null) return@LaunchedEffect
            refreshing = true
            rows = emptyList()
            browseState = ""
            try {
                if (query.isNotBlank()) delay(300)
                rows = runInterruptible(Dispatchers.IO) { catalog.browse(query.trim()) }
                if (rows.isEmpty()) browseState = "No matching Android packages."
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { browseState = e.readable() }
            finally { refreshing = false }
        }

        fun back() { selected = null; publisher = null }
        BackHandler(enabled = selected != null) { back() }
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Column(Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 18.dp)) {
                Row(Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                    if (selected == null) {
                        Image(painterResource(R.drawable.hapstore), null, Modifier.size(36.dp))
                        Spacer(Modifier.width(10.dp))
                        Text("Hapstore", Modifier.weight(1f), style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
                    } else {
                        IconButton(onClick = { back() }) { Glyph(R.drawable.ic_back, "Back") }
                        Text(if (tab == 0) "Browse" else "Installed", Modifier.weight(1f),
                            style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    }
                    FilledTonalIconButton(onClick = { revision++; browseRevision++ }) { Glyph(R.drawable.ic_refresh, "Refresh") }
                }
                if (operation.isNotEmpty()) {
                    Surface(color = MaterialTheme.colorScheme.secondaryContainer, shape = MaterialTheme.shapes.medium) {
                        Row(Modifier.fillMaxWidth().padding(start = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                            Text(operation, Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                            TextButton(onClick = { packages.dismissStatus(operation); operation = "" }) { Text("Dismiss") }
                        }
                    }
                }
                val pending = remember(revision) { packages.pendingPackage() }
                if (pending != null) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Pending · $pending", Modifier.weight(1f))
                        TextButton(onClick = {
                            scope.launch {
                                try { withContext(Dispatchers.IO) { packages.cancelPending() } }
                                catch (e: Exception) { operation = e.readable() }
                                revision++
                            }
                        }) { Text("Cancel request") }
                    }
                }
                if (inventoryError.isNotEmpty()) Text(inventoryError, color = MaterialTheme.colorScheme.error)
                val id = selected
                if (id != null) {
                    val app = rows.find { it.packageId == id && it.publisher == publisher }
                    val device = inventory.find { it.packageId == id }
                    key(id, publisher) {
                        Detail(id, publisher, app, device, inventoryReady, pending, browseRevision)
                    }
                } else {
                    Column(Modifier.fillMaxWidth().weight(1f)) {
                        if (tab == 0) {
                            OutlinedTextField(query, { query = it.take(160) }, Modifier.fillMaxWidth().padding(bottom = 14.dp),
                                placeholder = { Text("Search packages") }, leadingIcon = { Glyph(R.drawable.ic_search, null) },
                                shape = RoundedCornerShape(18.dp), singleLine = true,
                                colors = OutlinedTextFieldDefaults.colors(unfocusedBorderColor = MaterialTheme.colorScheme.outlineVariant,
                                    unfocusedContainerColor = MaterialTheme.colorScheme.surface))
                            if (refreshing) LinearProgressIndicator(Modifier.fillMaxWidth())
                            if (browseState.isNotEmpty()) Text(browseState)
                            LazyColumn(contentPadding = PaddingValues(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                                if (query.isBlank() && rows.isNotEmpty()) item(key = "spotlight") {
                                    val first = rows.first()
                                    CatalogHighlight(first) { selected = first.packageId; publisher = first.publisher }
                                }
                                val rest = if (query.isBlank()) rows.drop(1) else rows
                                items(rest, key = { it.publisher + "/" + it.packageId }) { row ->
                                    StoreRow(row.name, row.packageId, row.summary, row.icon) {
                                        selected = row.packageId; publisher = row.publisher
                                    }
                                }
                            }
                        } else {
                            Text("Installed", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
                            Text("User apps visible in this Android profile", Modifier.padding(top = 2.dp, bottom = 14.dp),
                                style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            if (inventoryReady && inventory.isEmpty()) Text("No visible user apps.")
                            LazyColumn(contentPadding = PaddingValues(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(7.dp)) {
                                items(inventory, key = { it.packageId }) { row ->
                                    StoreRow(row.label, row.packageId, "${row.version} · " +
                                        if (row.publisher != null) "Managed by Hapstore" else "Installed outside Hapstore",
                                        null, installed = true) {
                                        selected = row.packageId
                                        publisher = row.publisher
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

    @Composable
    private fun Detail(
        id: String, publisher: String?, listing: CatalogApp?, device: DeviceApp?,
        inventoryReady: Boolean, pending: String?, refresh: Int,
    ) {
        var app by remember { mutableStateOf(listing) }
        var release by remember { mutableStateOf<CatalogApk?>(null) }
        var error by remember { mutableStateOf("") }
        var blocked by remember { mutableStateOf<String?>(null) }
        var loading by remember { mutableStateOf(false) }
        var busy by remember { mutableStateOf(false) }
        val scope = rememberCoroutineScope()
        LaunchedEffect(publisher, refresh) {
            if (publisher == null) return@LaunchedEffect
            loading = true
            release = null
            error = ""
            try {
                val entry = listing ?: runInterruptible(Dispatchers.IO) { catalog.find(id, publisher) }
                app = entry
                release = entry?.let { runInterruptible(Dispatchers.IO) { catalog.latest(it) } }
                if (release == null) error = "No compatible signed release found."
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { error = e.readable() }
            finally { loading = false }
        }
        val apk = release?.apk
        LaunchedEffect(apk, revision) {
            blocked = try {
                apk?.let { withContext(Dispatchers.IO) { packages.blockReason(it) } }
            } catch (e: CancellationException) { throw e }
            catch (e: Exception) { e.readable() }
        }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(12.dp), contentPadding = PaddingValues(vertical = 12.dp)) {
            item {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    AppIcon(app?.name ?: device?.label ?: id, id, app?.icon, 76.dp, installed = device != null)
                    Column {
                        Text(app?.name ?: device?.label ?: id, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                        Text(id, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            if (!app?.summary.isNullOrBlank()) item { Text(app!!.summary, style = MaterialTheme.typography.bodyLarge) }
            if (device != null) item {
                InfoCard("Installed · ${device.version} (${device.versionCode})",
                    if (device.publisher != null) "Managed by Hapstore" else "Installed outside Hapstore")
            }
            if (loading) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
            if (error.isNotEmpty()) item { Text(error) }
            release?.let { choice -> item {
                InfoCard("Available · ${choice.apk.version} (${choice.apk.versionCode})",
                    if (choice.releaseSigner == Catalog.INDEXER) "Release signed by Zapstore indexer"
                    else "Release signed by listing publisher")
            } }
            if (apk != null) item {
                val current = device?.versionCode == apk.versionCode && device.publisher == apk.publisher
                if (!current && blocked != null) Text(blocked!!)
                if (current) Text("This version is installed.")
                else Button(modifier = Modifier.fillMaxWidth().height(48.dp), enabled = inventoryReady && !busy && pending == null && blocked == null, onClick = {
                    if (!packageManager.canRequestPackageInstalls()) {
                        operation = "Allow installs from Hapstore in Android settings, then return and tap again."
                        try { startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))) }
                        catch (e: RuntimeException) { operation = e.readable() }
                    } else scope.launch {
                        busy = true
                        operation = "Checking APK for $id…"
                        try { withContext(Dispatchers.IO) { packages.install(apk) } }
                        catch (e: CancellationException) { throw e }
                        catch (e: Exception) { operation = e.readable() }
                        finally { busy = false; revision++ }
                    }
                }) { Text(if (device == null) "Install" else "Update") }
            }
            if (publisher != null) item {
                Surface(shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surfaceContainer) {
                    Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(5.dp)) {
                        Text(if (publisher == Catalog.INDEXER) "Zapstore indexer" else "Listing publisher",
                            style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.Bold)
                        SelectionContainer { Text(publisher, style = MaterialTheme.typography.bodySmall) }
                        if (release != null) Text("Signature verified · No Haps audit evaluated", style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            if (device?.canRemove == true) item {
                OutlinedButton(enabled = pending == null && !busy, onClick = {
                    try { removing = id; remove.launch(packages.uninstallIntent(id)) }
                    catch (e: RuntimeException) { removing = null; operation = e.readable() }
                }) { Text("Remove from this profile") }
            }
            if (publisher == null && device == null && inventoryReady) item { Text("This app is no longer installed.") }
        }
    }
}

private fun Exception.readable(): String = localizedMessage?.take(360) ?: "The operation could not be completed."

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
private fun CatalogHighlight(app: CatalogApp, click: () -> Unit) {
    val ink = Color(0xFF34243E)
    Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(24.dp))
        .background(Brush.linearGradient(listOf(Color(0xFFEDC4DD), Color(0xFFD8CFEF), Color(0xFFC5DBE8))))
        .clickable(onClick = click).padding(20.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
            AppIcon(app.name, app.packageId, app.icon, 62.dp)
            Column(Modifier.weight(1f)) {
                Text(app.name, color = ink, style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold, maxLines = 2, overflow = TextOverflow.Ellipsis)
                Text(app.packageId, color = ink, style = MaterialTheme.typography.bodySmall)
            }
        }
        if (app.summary.isNotBlank()) Text(app.summary, Modifier.padding(top = 14.dp), maxLines = 3,
            overflow = TextOverflow.Ellipsis, color = ink, style = MaterialTheme.typography.bodyLarge)
    }
}

@Composable
private fun StoreRow(title: String, id: String, detail: String, icon: String?, installed: Boolean = false, click: () -> Unit) {
    Surface(Modifier.fillMaxWidth(), shape = MaterialTheme.shapes.large, color = MaterialTheme.colorScheme.surface) {
        Row(Modifier.clickable(onClick = click).padding(horizontal = 12.dp, vertical = 13.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            AppIcon(title, id, icon, 52.dp, installed)
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold, maxLines = 1,
                    overflow = TextOverflow.Ellipsis)
                Text(id, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary,
                    maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (detail.isNotBlank()) Text(detail, maxLines = 2, overflow = TextOverflow.Ellipsis,
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Glyph(R.drawable.ic_forward, null)
        }
    }
}
