package app.nexuscloud.desktop

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.text.format.DateUtils
import android.util.Log
import android.util.SizeF
import android.widget.RemoteViews
import org.json.JSONObject
import java.io.File

/**
 * The HearthDrive home-screen widget: how the photo backup stands ("Backed
 * up 2 hours ago to Home", or its progress while it runs), with buttons for
 * Back up now, Scan, Files and Photos. At one row high it keeps the status
 * and Back up now.
 *
 * The node, in NodeService's process, hands the backup's state over through
 * [NodeService.showBackup] whenever it changes (see transfers.rs); it is kept
 * in a small file in the app's private folder, which this process reads when
 * it draws the widget. The buttons open the app at a page, as the
 * long-press shortcuts do.
 */
class BackupWidget : AppWidgetProvider() {
  override fun onUpdate(context: Context, manager: AppWidgetManager, ids: IntArray) {
    for (id in ids) draw(context, manager, id)
  }

  override fun onAppWidgetOptionsChanged(context: Context, manager: AppWidgetManager, id: Int, options: Bundle) {
    draw(context, manager, id)
  }

  companion object {
    private const val TAG = "NexusWidget"
    private const val FILE = "widget-backup.json"

    /** Keeps the backup's state (JSON from the node) and redraws the widgets. */
    fun save(context: Context, json: String) {
      try {
        val file = File(context.filesDir, FILE)
        val part = File(context.filesDir, "$FILE.part")
        part.writeText(json)
        if (!part.renameTo(file)) {
          file.delete()
          part.renameTo(file)
        }
      } catch (e: Exception) {
        Log.w(TAG, "Could not keep the backup state: $e")
        return
      }
      redrawAll(context)
    }

    fun redrawAll(context: Context) {
      val manager = AppWidgetManager.getInstance(context) ?: return
      val ids = manager.getAppWidgetIds(ComponentName(context, BackupWidget::class.java))
      for (id in ids) draw(context, manager, id)
    }

    private fun draw(context: Context, manager: AppWidgetManager, id: Int) {
      val status = statusText(context)
      val views = if (Build.VERSION.SDK_INT >= 31) {
        // The launcher picks the largest of these that fits the widget.
        RemoteViews(
          mapOf(
            SizeF(180f, 40f) to small(context, status),
            SizeF(180f, 110f) to large(context, status),
          )
        )
      } else {
        val height = manager.getAppWidgetOptions(id).getInt(AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT, 110)
        if (height < 100) small(context, status) else large(context, status)
      }
      try {
        manager.updateAppWidget(id, views)
      } catch (e: Exception) {
        Log.w(TAG, "Could not draw the widget: $e")
      }
    }

    private class Status(val text: String, val alert: Boolean)

    private fun large(context: Context, status: Status): RemoteViews =
      RemoteViews(context.packageName, R.layout.widget_backup).apply {
        fill(context, status)
        setOnClickPendingIntent(R.id.scan, open(context, "scan", 12))
        setOnClickPendingIntent(R.id.files, open(context, "files", 13))
        setOnClickPendingIntent(R.id.photos, open(context, "photos", 14))
      }

    private fun small(context: Context, status: Status): RemoteViews =
      RemoteViews(context.packageName, R.layout.widget_backup_small).apply { fill(context, status) }

    private fun RemoteViews.fill(context: Context, status: Status) {
      setTextViewText(R.id.status, status.text)
      setTextColor(R.id.status, context.getColor(if (status.alert) R.color.widget_alert else R.color.widget_muted))
      setOnClickPendingIntent(R.id.open_backup, open(context, "backup", 10))
      setOnClickPendingIntent(R.id.back_up, open(context, "backup?run=1", 11))
    }

    /** Opens the app at [route] (one MainActivity accepts from shortcuts). */
    private fun open(context: Context, route: String, code: Int): PendingIntent =
      PendingIntent.getActivity(
        context, code,
        Intent(context, MainActivity::class.java)
          .setAction(MainActivity.ACTION_SHORTCUT)
          .putExtra(MainActivity.EXTRA_ROUTE, route)
          .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
      )

    private fun statusText(context: Context): Status {
      val json = try {
        JSONObject(File(context.filesDir, FILE).readText())
      } catch (e: Exception) {
        // The node has not said anything yet: the app was never opened.
        return Status(context.getString(R.string.widget_status_unknown), false)
      }
      val device = json.optString("device")
      return when (json.optString("state")) {
        "none" -> Status(context.getString(R.string.widget_status_none), false)
        "off" -> Status(context.getString(R.string.widget_status_off), false)
        "failed" -> Status(context.getString(R.string.widget_status_failed), true)
        "running" -> {
          val total = json.optLong("total")
          if (total > 0) Status(context.getString(R.string.widget_status_running, json.optLong("done"), total), false)
          else Status(context.getString(R.string.widget_status_waiting, device), false)
        }
        else -> {
          val at = if (json.isNull("last_ok_at")) 0L else json.optLong("last_ok_at")
          if (at <= 0) return Status(context.getString(R.string.widget_status_never, device), false)
          val now = System.currentTimeMillis()
          val ago = if (now - at < DateUtils.MINUTE_IN_MILLIS) context.getString(R.string.widget_just_now)
            else DateUtils.getRelativeTimeSpanString(at, now, DateUtils.MINUTE_IN_MILLIS).toString()
          Status(context.getString(R.string.widget_status_ok, ago, device), false)
        }
      }
    }
  }
}
