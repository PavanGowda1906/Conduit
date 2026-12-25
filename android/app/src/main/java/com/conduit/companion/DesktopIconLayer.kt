package com.conduit.companion

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.drawable.Drawable
import android.util.AttributeSet
import android.view.ContextMenu
import android.view.LayoutInflater
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.TextView
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * App icons on the PC Mode desktop, below its windows. A click opens the app, dragging moves the icon, and
 * a right-click or long press opens a menu. What happens then is the activity's.
 */
class DesktopIconLayer @JvmOverloads constructor(context: Context, attrs: AttributeSet? = null) : ViewGroup(context, attrs) {
    class Face(val label: String, val picture: Drawable)

    var onOpen: (String) -> Unit = {}
    var onMoved: (List<DesktopIcon>) -> Unit = {}

    /** `null` for the desktop itself. */
    var onMenu: (ContextMenu, String?) -> Unit = { _, _ -> }

    /** Space for what the desktop shows at its top. */
    var topSpace: Int = 0
        set(value) {
            if (field == value) return
            field = value
            requestLayout()
        }

    private var icons: List<DesktopIcon> = emptyList()
    private var cells: List<DesktopCell?> = emptyList()
    private var grid = DesktopGrid(0, 0, 0, 0, 1)
    private val cellSize = dp(CELL)
    private val slop = ViewConfiguration.get(context).scaledTouchSlop

    /** The icon under the pointer. */
    private var held: View? = null
    private var lifted = false
    private var downX = 0f
    private var downY = 0f

    init {
        clipToPadding = false
        // Asks for its menu on a right-click or a long press beside the icons.
        setOnCreateContextMenuListener { menu, _, _ -> onMenu(menu, null) }
    }

    /** [faces]: names and pictures by package; an app without one is not installed and not shown. */
    fun show(all: List<DesktopIcon>, faces: Map<String, Face>) {
        val next = all.filter { it.packageName in faces }
        if (next.map { it.packageName } != icons.map { it.packageName }) {
            letGo()
            removeAllViews()
            next.forEach { addView(iconView(it.packageName)) }
        }
        icons = next
        next.forEachIndexed { i, icon ->
            val face = faces.getValue(icon.packageName)
            val view = getChildAt(i)
            view.contentDescription = face.label
            view.findViewById<TextView>(R.id.desktop_icon_name).text = face.label
            val picture = view.findViewById<ImageView>(R.id.desktop_icon_picture)
            if (picture.drawable !== face.picture) picture.setImageDrawable(face.picture)
        }
        // Nothing to arrange on a desktop without icons: a right-click there does nothing, as before.
        isLongClickable = next.isNotEmpty()
        requestLayout()
    }

    private fun iconView(packageName: String): View =
        LayoutInflater.from(context).inflate(R.layout.desktop_icon, this, false).apply {
            setOnClickListener { onOpen(packageName) }
            setOnCreateContextMenuListener { menu, _, _ -> onMenu(menu, packageName) }
        }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val inner = MeasureSpec.makeMeasureSpec(cellSize - 2 * dp(GAP), MeasureSpec.EXACTLY)
        for (i in 0 until childCount) getChildAt(i).measure(inner, inner)
        setMeasuredDimension(getDefaultSize(0, widthMeasureSpec), getDefaultSize(0, heightMeasureSpec))
    }

    override fun onLayout(changed: Boolean, l: Int, t: Int, r: Int, b: Int) {
        grid = DesktopGrid(r - l, b - t, dp(LEFT), topSpace, cellSize)
        cells = DesktopIcons.cells(icons, grid.columns, grid.rows)
        for (i in 0 until childCount) {
            val view = getChildAt(i)
            val cell = cells.getOrNull(i)
            view.visibility = if (cell == null) INVISIBLE else VISIBLE
            if (cell == null) continue
            val x = grid.x(cell) + dp(GAP)
            val y = grid.y(cell) + dp(GAP)
            view.layout(x, y, x + view.measuredWidth, y + view.measuredHeight)
        }
    }

    // MARK: Dragging

    override fun onInterceptTouchEvent(e: MotionEvent): Boolean {
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                letGo()
                downX = e.x
                downY = e.y
                val primary = e.buttonState == 0 || e.buttonState == MotionEvent.BUTTON_PRIMARY
                held = if (primary) iconAt(e.x, e.y) else null
            }
            MotionEvent.ACTION_MOVE -> {
                val icon = held ?: return false
                if (hypot(e.x - downX, e.y - downY) < slop) return false
                // No click any more.
                lifted = true
                icon.bringForward(true)
                follow(e)
                return true
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> letGo()
        }
        return false
    }

    @SuppressLint("ClickableViewAccessibility") // Dragging only; the icons themselves are clicked.
    override fun onTouchEvent(e: MotionEvent): Boolean {
        if (!lifted) return super.onTouchEvent(e)
        when (e.actionMasked) {
            MotionEvent.ACTION_MOVE -> follow(e)
            MotionEvent.ACTION_UP -> {
                val index = held?.let(::indexOfChild) ?: -1
                val to = grid.at(e.x, e.y)
                letGo()
                if (index >= 0 && to != null) onMoved(DesktopIcons.drop(icons, cells, index, to))
            }
            MotionEvent.ACTION_CANCEL -> letGo()
        }
        return true
    }

    /** A menu ends the gesture that opened it. */
    override fun showContextMenuForChild(originalView: View, x: Float, y: Float): Boolean {
        letGo()
        return super.showContextMenuForChild(originalView, x, y)
    }

    private fun follow(e: MotionEvent) {
        held?.translationX = e.x - downX
        held?.translationY = e.y - downY
    }

    private fun letGo() {
        held?.run {
            translationX = 0f
            translationY = 0f
            bringForward(false)
        }
        held = null
        lifted = false
    }

    /** Above the others, without a new order of the children. */
    private fun View.bringForward(on: Boolean) {
        translationZ = if (on) dp(8).toFloat() else 0f
        alpha = if (on) 0.85f else 1f
    }

    private fun iconAt(x: Float, y: Float): View? = (0 until childCount).map(::getChildAt).firstOrNull {
        it.visibility == VISIBLE && x >= it.left && x < it.right && y >= it.top && y < it.bottom
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).roundToInt()

    private companion object {
        /** The same as in the Linux app. */
        const val CELL = 100
        const val LEFT = 14
        const val GAP = 3
    }
}
