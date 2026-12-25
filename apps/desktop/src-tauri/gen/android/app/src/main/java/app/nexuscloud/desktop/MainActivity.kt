package app.nexuscloud.desktop

import android.Manifest
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.ClipData
import android.content.ComponentName
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageInstaller
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Log
import android.webkit.JavascriptInterface
import android.webkit.MimeTypeMap
import android.webkit.WebView
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.view.WindowCompat
import java.io.File
import org.json.JSONArray

/**
 * The app's only screen. Besides hosting the web view it:
 *
 * - starts [NodeService], which runs this phone's node in the background
 *   (asking once for permission to show its notification), and closes
 *   when the notification's Quit is tapped;
 * - asks for permission to read photos and videos, for backup, through a
 *   small `window.NexusAndroid` bridge the page can call, and for access to
 *   all files when the person shows the phone's storage in HearthDrive;
 * - scans paper documents with Google's scanner into a PDF in the same
 *   inbox as shares, which the page sends to the computer chosen for scans;
 * - receives files shared to HearthDrive from other apps (the share menu) and
 *   copies them into `<cache>/shared`, where the node sends them from once
 *   the person picks a computer and folder;
 * - hands files fetched from the node to other apps ("Open with" and
 *   Android's share menu), and opens the page a home-screen shortcut
 *   points at;
 * - hands an update the node received and verified to Android's package
 *   installer: when the person taps Install, or by itself once the app goes
 *   to the background (Android 12 and later lets an app update itself
 *   without asking).
 */
class MainActivity : TauriActivity() {
  private var webView: WebView? = null

  /** Where a home-screen shortcut asked to go, until the page takes it. */
  @Volatile private var launchRoute: String? = null

  /** Set while Android's "All files access" setting is open for HearthDrive. */
  @Volatile private var askingAllFiles = false

  /** The verified update to install once the app is in the background. */
  @Volatile private var quietUpdate: String? = null

  /** Hears the background service quitting, or not being allowed to run. */
  private val nodeEvents = object : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
      when (intent.action) {
        NodeService.ACTION_QUITTING -> finishAndRemoveTask()
        NodeService.ACTION_UNAVAILABLE -> NodeService.startInProcess(this@MainActivity)
      }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    // The app draws its own background under the system bars. It starts dark,
    // so their icons start light; the page says when it is light
    // (`setLightTheme`).
    enableEdgeToEdge(
      statusBarStyle = SystemBarStyle.dark(Color.TRANSPARENT),
      navigationBarStyle = SystemBarStyle.dark(Color.TRANSPARENT)
    )
    super.onCreate(savedInstanceState)
    val filter = IntentFilter().apply {
      addAction(NodeService.ACTION_QUITTING)
      addAction(NodeService.ACTION_UNAVAILABLE)
    }
    ContextCompat.registerReceiver(this, nodeEvents, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
    // The node runs in the background service. If Android will not start
    // it, it runs in this process instead, while the app is open.
    if (!NodeService.start(this)) NodeService.startInProcess(this)
    // A recreated activity (after rotation, say) already took its share.
    if (savedInstanceState == null) {
      receiveShortcut(intent)
      receiveShare(intent)
      askForNotifications()
    }
  }

  override fun onDestroy() {
    try { unregisterReceiver(nodeEvents) } catch (_: Exception) {}
    super.onDestroy()
  }

  /**
   * Android 13 and later hide the background service's notification (with
   * its Quit button) and HearthDrive's other notifications until allowed.
   * Asked once; it can be turned on later in Android's settings.
   */
  private fun askForNotifications() {
    if (Build.VERSION.SDK_INT < 33) return
    if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return
    val prefs = getSharedPreferences("app", MODE_PRIVATE)
    if (prefs.getBoolean("askedNotifications", false)) return
    prefs.edit().putBoolean("askedNotifications", true).apply()
    requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS)) { }
  }

  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    if (receiveShortcut(intent)) notifyPage("nexus-route")
    receiveShare(intent)
  }

  override fun onResume() {
    super.onResume()
    // Back from the "All files access" setting: tell the page what was chosen.
    if (askingAllFiles) {
      askingAllFiles = false
      notifyPage("nexus-all-files")
    }
    // Keeps the widget's "Backed up 2 hours ago" current between its updates.
    BackupWidget.redrawAll(this)
  }

  override fun onStop() {
    super.onStop()
    // Out of sight: install a waiting update by itself, if the page asked
    // for that and Android allows it without asking. The app is closed
    // while it installs; the new version starts when it is next opened.
    val path = quietUpdate ?: return
    if (!canUpdateQuietly()) return
    quietUpdate = null
    Thread { installUpdate(path, interactive = false) }.start()
  }

  override fun onWebViewCreate(webView: WebView) {
    this.webView = webView
    // Android 12+ stretches the whole view when a list is pulled past its
    // end, which moved the bottom bar with it. The page scrolls its own lists.
    webView.overScrollMode = android.view.View.OVER_SCROLL_NEVER
    // The web view can be tapped, so screen readers want a name for it.
    webView.contentDescription = "HearthDrive"
    webView.addJavascriptInterface(Bridge(), "NexusAndroid")
  }

  /**
   * A new text or display size, like rotation, does not recreate this
   * activity (`configChanges` in the manifest): that loaded the page afresh
   * and left Back closing the app. A web view reads the text size only when
   * it is made, so it is passed on here.
   */
  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    webView?.settings?.textZoom = Math.round(newConfig.fontScale * 100)
  }

  /** Tells the page something changed, as a DOM event on `window`. */
  private fun notifyPage(event: String) {
    runOnUiThread { webView?.evaluateJavascript("window.dispatchEvent(new Event('$event'))", null) }
  }

  /** Like [notifyPage], with a message the page reads as `event.detail`. */
  private fun notifyPage(event: String, detail: String) {
    val quoted = org.json.JSONObject.quote(detail)
    runOnUiThread {
      webView?.evaluateJavascript("window.dispatchEvent(new CustomEvent('$event', { detail: $quoted }))", null)
    }
  }

  // -- Uploads -------------------------------------------------------------

  /** Android's picker for Upload; see [Bridge.pickFiles]. */
  private val pickLauncher = registerForActivityResult(
    androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments()
  ) { uris ->
    if (uris.isEmpty()) {
      notifyPage("nexus-picked", "")
      return@registerForActivityResult
    }
    val batch = java.util.UUID.randomUUID().toString()
    val dir = File(cacheDir, "shared/.uploads/$batch").apply { mkdirs() }
    notifyPage("nexus-picking", uris.size.toString())
    Thread {
      val names = JSONArray()
      for (uri in uris) {
        try {
          copyIn(uri, dir)?.let { names.put(it) }
        } catch (e: Exception) {
          Logger.warn("Could not read a file to upload: $e")
        }
      }
      notifyPage("nexus-picked", org.json.JSONObject().put("batch", batch).put("names", names).toString())
    }.start()
  }

  // -- Scanning documents --------------------------------------------------

  /** Google's scanner screen; its PDF goes into the inbox like a share. */
  private val scanLauncher = registerForActivityResult(
    androidx.activity.result.contract.ActivityResultContracts.StartIntentSenderForResult()
  ) { result ->
    if (result.resultCode != RESULT_OK) return@registerForActivityResult
    val scan = com.google.mlkit.vision.documentscanner.GmsDocumentScanningResult.fromActivityResultIntent(result.data)
    val pdf = scan?.pdf?.uri ?: return@registerForActivityResult
    val inbox = File(cacheDir, "shared").apply { mkdirs() }
    Thread {
      try {
        val stamp = java.text.SimpleDateFormat("yyyy-MM-dd HH.mm.ss", java.util.Locale.ROOT).format(java.util.Date())
        val name = uniqueName(inbox, "Scan $stamp.pdf")
        val partial = File(inbox, "$name.part")
        contentResolver.openInputStream(pdf)?.use { input ->
          partial.outputStream().use { output -> input.copyTo(output, 256 * 1024) }
        }
        partial.renameTo(File(inbox, name))
        notifyPage("nexus-scanned")
      } catch (e: Exception) {
        Logger.warn("Could not keep a scan: $e")
        notifyPage("nexus-scan-failed", "The scan could not be saved")
      }
    }.start()
  }

  private fun startScan() {
    val options = com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions.Builder()
      .setGalleryImportAllowed(true)
      .setPageLimit(50)
      .setResultFormats(com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions.RESULT_FORMAT_PDF)
      .setScannerMode(com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions.SCANNER_MODE_FULL)
      .build()
    com.google.mlkit.vision.documentscanner.GmsDocumentScanning.getClient(options)
      .getStartScanIntent(this)
      .addOnSuccessListener { sender ->
        scanLauncher.launch(androidx.activity.result.IntentSenderRequest.Builder(sender).build())
      }
      .addOnFailureListener { e ->
        Logger.warn("The scanner could not start: $e")
        notifyPage("nexus-scan-failed", "The scanner could not start. It needs Google Play services on this phone.")
      }
  }

  // -- Photos and videos ---------------------------------------------------

  private fun mediaPermissions(): Array<String> =
    if (Build.VERSION.SDK_INT >= 33) {
      arrayOf(Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.READ_MEDIA_VIDEO)
    } else {
      arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE)
    }

  private fun hasMediaAccess(): Boolean =
    mediaPermissions().all { ContextCompat.checkSelfPermission(this, it) == PackageManager.PERMISSION_GRANTED }

  // -- All files -----------------------------------------------------------

  private fun legacyStoragePermissions(): Array<String> =
    arrayOf(Manifest.permission.READ_EXTERNAL_STORAGE, Manifest.permission.WRITE_EXTERNAL_STORAGE)

  private fun hasAllFiles(): Boolean =
    if (Build.VERSION.SDK_INT >= 30) {
      Environment.isExternalStorageManager()
    } else {
      legacyStoragePermissions().all { ContextCompat.checkSelfPermission(this, it) == PackageManager.PERMISSION_GRANTED }
    }

  /** Android 11 and later: opens the setting; earlier: the permission prompt. */
  private fun requestAllFiles() {
    if (Build.VERSION.SDK_INT < 30) {
      requestPermissions(legacyStoragePermissions()) { notifyPage("nexus-all-files") }
      return
    }
    askingAllFiles = true
    val forApp = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, Uri.fromParts("package", packageName, null))
    try {
      startActivity(forApp)
    } catch (e: Exception) {
      try {
        startActivity(Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION))
      } catch (e: Exception) {
        askingAllFiles = false
        notifyPage("nexus-all-files")
      }
    }
  }

  inner class Bridge {
    /** Whether HearthDrive may read and change all files on the phone. */
    @JavascriptInterface
    fun hasAllFiles(): Boolean = this@MainActivity.hasAllFiles()

    /** The page's theme, so that the clock and battery can be read over it. */
    @JavascriptInterface
    fun setLightTheme(light: Boolean) {
      runOnUiThread {
        WindowCompat.getInsetsController(window, window.decorView).apply {
          isAppearanceLightStatusBars = light
          isAppearanceLightNavigationBars = light
        }
      }
    }

    /** Asks for access to all files; the page hears `nexus-all-files` after. */
    @JavascriptInterface
    fun requestAllFiles() {
      runOnUiThread { this@MainActivity.requestAllFiles() }
    }

    @JavascriptInterface
    fun hasMediaAccess(): Boolean = this@MainActivity.hasMediaAccess()

    /** Shows Android's permission prompt; the page hears `nexus-media-access` after. */
    @JavascriptInterface
    fun requestMediaAccess() {
      runOnUiThread {
        this@MainActivity.requestPermissions(mediaPermissions()) { notifyPage("nexus-media-access") }
      }
    }

    /**
     * Opens Android's installer for the update package at [path], which the
     * node verified (signature, size and hash) before keeping it. Only the
     * node's own update package is accepted. Returns `started`,
     * `permission` (HearthDrive must first be allowed to install apps; the
     * setting is opened) or `missing`.
     */
    @JavascriptInterface
    fun installUpdate(path: String): String = this@MainActivity.installUpdate(path, interactive = true)

    /** The update to install once the app is in the background ('' for none). */
    @JavascriptInterface
    fun installInBackground(path: String) {
      quietUpdate = path.ifEmpty { null }
    }

    /** Whether updates can install without asking (Android 12 and later, once allowed). */
    @JavascriptInterface
    fun canUpdateQuietly(): Boolean = this@MainActivity.canUpdateQuietly()

    /**
     * Opens a file the page fetched into the cache (see `fetch_for_app`)
     * with another app, letting the person choose which. Returns `opened`,
     * `none` (no app opens this kind of file) or `missing`.
     */
    @JavascriptInterface
    fun openFile(path: String): String {
      val file = handoffFile(path) ?: return "missing"
      val uri = FileProvider.getUriForFile(this@MainActivity, "$packageName.fileprovider", file)
      val view = Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, mimeOf(file.name))
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      if (packageManager.queryIntentActivities(view, 0).none { it.activityInfo.packageName != packageName }) return "none"
      runOnUiThread { startActivity(withoutSelf(Intent.createChooser(view, getString(R.string.open_with)))) }
      return "opened"
    }

    /**
     * Opens Android's share menu for files the page fetched into the cache.
     * [pathsJson] is a JSON list of paths. Returns `shared` or `missing`.
     */
    @JavascriptInterface
    fun shareFiles(pathsJson: String): String {
      val list = try { JSONArray(pathsJson) } catch (e: Exception) { return "missing" }
      val files = (0 until list.length()).mapNotNull { handoffFile(list.optString(it)) }
      if (files.isEmpty() || files.size != list.length()) return "missing"
      val uris = files.map { FileProvider.getUriForFile(this@MainActivity, "$packageName.fileprovider", it) }
      val types = files.map { mimeOf(it.name) }.distinct()
      val type = when {
        types.size == 1 -> types[0]
        types.all { it.substringBefore('/') == types[0].substringBefore('/') } -> types[0].substringBefore('/') + "/*"
        else -> "*/*"
      }
      val send = if (uris.size == 1) {
        Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris[0])
      } else {
        Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
      }
      send.type = type
      send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      // Lets the receiving app read every file, and the share menu preview them.
      send.clipData = ClipData.newUri(contentResolver, files[0].name, uris[0]).apply {
        uris.drop(1).forEach { addItem(ClipData.Item(it)) }
      }
      runOnUiThread { startActivity(withoutSelf(Intent.createChooser(send, null))) }
      return "shared"
    }

    /** The page a home-screen shortcut opened the app at, once ('' for none). */
    @JavascriptInterface
    fun takeLaunchRoute(): String {
      val route = launchRoute ?: return ""
      launchRoute = null
      return route
    }

    /** Opens Google's document scanner; see [startScan]. */
    @JavascriptInterface
    fun scanDocument() {
      runOnUiThread { startScan() }
    }

    /**
     * Opens Android's file picker for Upload. The picked files are copied
     * into an upload batch in the inbox, which the node sends in the
     * background; the page hears `nexus-picking` (detail: how many) as
     * copying starts, then `nexus-picked` (detail: JSON `{batch, names}`,
     * or '' when nothing was picked).
     */
    @JavascriptInterface
    fun pickFiles() {
      runOnUiThread { pickLauncher.launch(arrayOf("*/*")) }
    }

    /** Opens this app's page in Android settings (when the prompt was turned off). */
    @JavascriptInterface
    fun openAppSettings() {
      runOnUiThread {
        startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
      }
    }
  }

  // -- Handing files to other apps ------------------------------------------

  /**
   * A file the page fetched for another app: only files under
   * `<cache>/open`, so the page cannot hand out anything else of the app's.
   */
  private fun handoffFile(path: String): File? {
    val file = try { File(path).canonicalFile } catch (e: Exception) { return null }
    val root = try { File(cacheDir, "open").canonicalFile } catch (e: Exception) { return null }
    if (!file.path.startsWith(root.path + File.separator) || !file.isFile) return null
    return file
  }

  private fun mimeOf(name: String): String {
    val ext = name.substringAfterLast('.', "").lowercase()
    return MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "application/octet-stream"
  }

  /** Leaves HearthDrive itself out of a chooser (sharing to itself sends it back). */
  private fun withoutSelf(chooser: Intent): Intent {
    if (Build.VERSION.SDK_INT >= 24) {
      chooser.putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, arrayOf(ComponentName(this, MainActivity::class.java)))
    }
    return chooser
  }

  // -- Home-screen shortcuts -------------------------------------------------

  /**
   * Home-screen shortcuts (res/xml/shortcuts.xml) open the app with
   * [EXTRA_ROUTE], a page of the app like `backup?run=1`. Only the pages
   * listed here are accepted. True if [intent] was one.
   */
  private fun receiveShortcut(intent: Intent?): Boolean {
    if (intent?.action != ACTION_SHORTCUT) return false
    val route = intent.getStringExtra(EXTRA_ROUTE) ?: return false
    intent.action = null
    if (route !in SHORTCUT_ROUTES) return false
    if (route == "scan") {
      // Straight into the scanner; the page shows Documents behind it.
      launchRoute = "documents"
      startScan()
    } else {
      launchRoute = route
    }
    return true
  }

  companion object {
    const val ACTION_SHORTCUT = "app.nexuscloud.desktop.action.SHORTCUT"
    const val EXTRA_ROUTE = "route"
    private val SHORTCUT_ROUTES = setOf("backup", "backup?run=1", "scan", "files", "photos", "transfers")
  }

  // -- Updates -------------------------------------------------------------

  /** Android 12 and later, with HearthDrive allowed to install apps. */
  private fun canUpdateQuietly(): Boolean =
    Build.VERSION.SDK_INT >= 31 && packageManager.canRequestPackageInstalls()

  /** The node's own verified update package, if [path] is it. */
  private fun updatePackage(path: String): File? {
    val file = try { File(path).canonicalFile } catch (e: Exception) { return null }
    val root = File(applicationInfo.dataDir).canonicalFile
    val expected = "updates" + File.separator + "android-aarch64" + File.separator + "package.apk"
    if (!file.path.startsWith(root.path + File.separator) || !file.path.endsWith(File.separator + expected) || !file.isFile) {
      return null
    }
    return file
  }

  /**
   * Hands the update at [path] to Android's package installer, in a
   * session that asks Android not to need the person (Android 12 and
   * later). If Android still wants them to confirm, its prompt is shown
   * when [interactive] (the person tapped Install), and the install is
   * dropped otherwise. Returns `started`, `permission` (HearthDrive must first be
   * allowed to install apps; the setting is opened) or `missing`.
   */
  private fun installUpdate(path: String, interactive: Boolean): String {
    val file = updatePackage(path) ?: return "missing"
    if (Build.VERSION.SDK_INT >= 26 && !packageManager.canRequestPackageInstalls()) {
      if (interactive) {
        runOnUiThread {
          startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName")))
        }
      }
      return "permission"
    }
    val installer = packageManager.packageInstaller
    val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
      setAppPackageName(packageName)
      if (Build.VERSION.SDK_INT >= 31) setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
    }
    val id = try {
      installer.createSession(params)
    } catch (e: Exception) {
      Log.w(TAG, "Could not start installing the update: $e")
      return "missing"
    }
    try {
      installer.openSession(id).use { session ->
        session.openWrite("package.apk", 0, file.length()).use { out ->
          file.inputStream().use { it.copyTo(out, 256 * 1024) }
          session.fsync(out)
        }
        val result = Intent(this, UpdateResultReceiver::class.java)
          .setPackage(packageName)
          .putExtra(UpdateResultReceiver.EXTRA_INTERACTIVE, interactive)
        // Mutable: the installer adds the outcome to it.
        val flags = PendingIntent.FLAG_UPDATE_CURRENT or (if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0)
        val pending = PendingIntent.getBroadcast(this, if (interactive) 1 else 2, result, flags)
        session.commit(pending.intentSender)
      }
    } catch (e: Exception) {
      Log.w(TAG, "Could not install the update: $e")
      try { installer.abandonSession(id) } catch (_: Exception) {}
      return "missing"
    }
    return "started"
  }

  // -- Share menu ----------------------------------------------------------

  private fun receiveShare(intent: Intent?) {
    if (intent == null) return
    val action = intent.action
    if (action != Intent.ACTION_SEND && action != Intent.ACTION_SEND_MULTIPLE) return
    val uris = mutableListOf<Uri>()
    if (action == Intent.ACTION_SEND) {
      streamExtra(intent)?.let { uris.add(it) }
    } else {
      streamListExtra(intent)?.let { uris.addAll(it) }
    }
    val text = if (uris.isEmpty()) intent.getStringExtra(Intent.EXTRA_TEXT) else null
    val subject = intent.getStringExtra(Intent.EXTRA_SUBJECT)
    // Handle each share once.
    intent.action = null
    val inbox = File(cacheDir, "shared").apply { mkdirs() }
    Thread {
      for (uri in uris) {
        try {
          copyIn(uri, inbox)
        } catch (e: Exception) {
          Logger.warn("Could not receive a shared file: $e")
        }
      }
      if (!text.isNullOrBlank()) {
        try {
          val name = uniqueName(inbox, safeName((subject?.take(60) ?: "Shared text") + ".txt"))
          File(inbox, name).writeText(text)
        } catch (e: Exception) {
          Logger.warn("Could not receive shared text: $e")
        }
      }
      notifyPage("nexus-shared")
    }.start()
  }

  @Suppress("DEPRECATION")
  private fun streamExtra(intent: Intent): Uri? =
    if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java)
    else intent.getParcelableExtra(Intent.EXTRA_STREAM)

  @Suppress("DEPRECATION")
  private fun streamListExtra(intent: Intent): List<Uri>? =
    if (Build.VERSION.SDK_INT >= 33) intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM, Uri::class.java)
    else intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM)

  /**
   * Copies one shared item into the inbox. Only content from other apps is
   * accepted: never `file://` paths or this app's own files, which another
   * app could otherwise trick HearthDrive into sending.
   */
  private fun copyIn(uri: Uri, inbox: File): String? {
    if (uri.scheme != ContentResolver.SCHEME_CONTENT) return null
    if (uri.authority == "$packageName.fileprovider") return null
    var name: String? = null
    contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
      if (c.moveToFirst()) name = c.getString(0)
    }
    val finalName = uniqueName(inbox, safeName(name ?: uri.lastPathSegment ?: "Shared file"))
    val partial = File(inbox, "$finalName.part")
    contentResolver.openInputStream(uri)?.use { input ->
      partial.outputStream().use { output -> input.copyTo(output, 256 * 1024) }
    } ?: return null
    return if (partial.renameTo(File(inbox, finalName))) finalName else null
  }

  /** A plain file name: no folders, control characters or leading dots. */
  private fun safeName(name: String): String {
    val cleaned = name
      .map { c -> if (c.isISOControl() || c in "/\\:*?\"<>|") '_' else c }
      .joinToString("")
      .trim()
      .trimStart('.')
      .take(180)
    return cleaned.ifEmpty { "Shared file" }
  }

  /** `name.ext`, or `name (2).ext` and so on if that is taken. */
  private fun uniqueName(dir: File, name: String): String {
    val dot = name.lastIndexOf('.')
    val (stem, ext) = if (dot > 0) name.substring(0, dot) to name.substring(dot) else name to ""
    var candidate = name
    var n = 2
    while (File(dir, candidate).exists() || File(dir, "$candidate.part").exists()) {
      candidate = "$stem ($n)$ext"
      n++
    }
    return candidate
  }
}

private const val TAG = "NexusUpdate"

/**
 * Hears how an update install went. If Android wants the person to
 * confirm, its prompt is shown when they tapped Install, and the install
 * is dropped when it was started in the background (it is tried again
 * next time, or the person taps Install).
 */
class UpdateResultReceiver : BroadcastReceiver() {
  companion object {
    const val EXTRA_INTERACTIVE = "app.nexuscloud.desktop.INTERACTIVE"
  }

  override fun onReceive(context: Context, intent: Intent) {
    val status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE)
    when (status) {
      PackageInstaller.STATUS_PENDING_USER_ACTION -> {
        if (intent.getBooleanExtra(EXTRA_INTERACTIVE, false)) {
          @Suppress("DEPRECATION")
          val confirm: Intent? =
            if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)
            else intent.getParcelableExtra(Intent.EXTRA_INTENT)
          confirm?.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)?.let { context.startActivity(it) }
        } else {
          val id = intent.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, -1)
          if (id >= 0) try { context.packageManager.packageInstaller.abandonSession(id) } catch (_: Exception) {}
        }
      }
      PackageInstaller.STATUS_SUCCESS -> Log.i(TAG, "Update installed")
      else -> Log.w(TAG, "Update not installed ($status): ${intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE)}")
    }
  }
}
