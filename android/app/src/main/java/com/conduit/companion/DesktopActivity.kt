package com.conduit.companion

import android.app.ActivityOptions
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.graphics.drawable.Drawable
import android.os.Build
import android.os.Bundle
import android.text.Editable
import android.text.TextWatcher
import android.view.Display
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.ImageView
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.recyclerview.widget.GridLayoutManager
import androidx.recyclerview.widget.RecyclerView
import com.google.android.material.materialswitch.MaterialSwitch
import java.util.concurrent.Executors
import kotlin.math.max
import kotlin.math.min

/**
 * Desktop app launcher for Conduit PC Mode (`scrcpy --new-display`).
 * Gives phones whose OEM secondary-display launcher is blank (e.g. vivo/Funtouch) a full
 * desktop grid that launches any installed app directly onto the virtual display.
 */
class DesktopActivity : AppCompatActivity() {
    data class AppTile(
        val packageName: String,
        val label: String,
        val isSystem: Boolean,
        val icon: Drawable?,
    )

    private val executor = Executors.newSingleThreadExecutor()
    private lateinit var adapter: AppAdapter
    private lateinit var searchInput: EditText
    private lateinit var systemSwitch: MaterialSwitch
    private lateinit var displayInfo: TextView

    private var allApps: List<AppTile> = emptyList()
    private var query: String = ""
    private var showSystem: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_desktop)

        searchInput = findViewById(R.id.desktop_search)
        systemSwitch = findViewById(R.id.desktop_system_switch)
        displayInfo = findViewById(R.id.desktop_display_info)
        val grid = findViewById<RecyclerView>(R.id.desktop_grid)

        val metrics = resources.displayMetrics
        val widthDp = (metrics.widthPixels / metrics.density).toInt()
        val columns = min(9, max(4, widthDp / 160))
        grid.layoutManager = GridLayoutManager(this, columns)

        adapter = AppAdapter { tile -> launchOnCurrentDisplay(tile.packageName) }
        grid.adapter = adapter
        displayInfo.text = getString(R.string.desktop_resolution, metrics.widthPixels, metrics.heightPixels)

        searchInput.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {
                query = s?.toString().orEmpty()
                applyFilter()
            }
            override fun afterTextChanged(s: Editable?) {}
        })

        systemSwitch.setOnCheckedChangeListener { _, checked ->
            showSystem = checked
            applyFilter()
        }

        loadApps()
    }

    override fun onDestroy() {
        executor.shutdownNow()
        super.onDestroy()
    }

    private fun loadApps() {
        val pm = packageManager
        val selfPkg = packageName
        executor.execute {
            val intent = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
            @Suppress("DEPRECATION")
            val resolved = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.queryIntentActivities(intent, PackageManager.ResolveInfoFlags.of(0))
            } else {
                pm.queryIntentActivities(intent, 0)
            }
            val seen = HashSet<String>()
            val tiles = ArrayList<AppTile>(resolved.size)
            for (ri in resolved) {
                val ai = ri.activityInfo?.applicationInfo ?: continue
                val pkg = ai.packageName ?: continue
                if (pkg == selfPkg || !seen.add(pkg)) continue
                val label = runCatching { ri.loadLabel(pm).toString() }.getOrNull()?.takeIf { it.isNotBlank() } ?: pkg
                val icon = runCatching { pm.getApplicationIcon(pkg) }.getOrNull()
                val isSystem = (ai.flags and ApplicationInfo.FLAG_SYSTEM) != 0
                tiles += AppTile(pkg, label, isSystem, icon)
            }
            tiles.sortWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it.label })
            runOnUiThread {
                if (!isFinishing && !isDestroyed) {
                    allApps = tiles
                    applyFilter()
                }
            }
        }
    }

    private fun applyFilter() {
        val q = query.trim()
        val filtered = allApps.filter { tile ->
            (showSystem || !tile.isSystem) &&
                (q.isEmpty() || tile.label.contains(q, ignoreCase = true) || tile.packageName.contains(q, ignoreCase = true))
        }
        adapter.submit(filtered)
    }

    private fun launchOnCurrentDisplay(pkg: String) {
        val launch = packageManager.getLaunchIntentForPackage(pkg) ?: return
        launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        val opts = ActivityOptions.makeBasic()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            opts.setLaunchDisplayId(currentDisplayId())
        }
        runCatching { startActivity(launch, opts.toBundle()) }
    }

    @Suppress("DEPRECATION")
    private fun currentDisplayId(): Int =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            display?.displayId ?: Display.DEFAULT_DISPLAY
        } else {
            windowManager.defaultDisplay.displayId
        }

    private class AppAdapter(
        private val onClick: (AppTile) -> Unit,
    ) : RecyclerView.Adapter<AppAdapter.Holder>() {
        private var items: List<AppTile> = emptyList()

        fun submit(newItems: List<AppTile>) {
            items = newItems
            notifyDataSetChanged()
        }

        override fun onCreateViewHolder(parent: ViewGroup, viewType: Int): Holder {
            val view = LayoutInflater.from(parent.context).inflate(R.layout.item_desktop_app, parent, false)
            return Holder(view, onClick)
        }

        override fun onBindViewHolder(holder: Holder, position: Int) {
            holder.bind(items[position])
        }

        override fun getItemCount(): Int = items.size

        class Holder(
            view: View,
            private val onClick: (AppTile) -> Unit,
        ) : RecyclerView.ViewHolder(view) {
            private val icon = view.findViewById<ImageView>(R.id.app_icon)
            private val label = view.findViewById<TextView>(R.id.app_label)
            private var current: AppTile? = null

            init {
                view.setOnClickListener { current?.let(onClick) }
            }

            fun bind(tile: AppTile) {
                current = tile
                label.text = tile.label
                icon.setImageDrawable(tile.icon)
            }
        }
    }
}
