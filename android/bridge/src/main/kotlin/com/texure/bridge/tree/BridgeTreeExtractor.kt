package com.texure.bridge.tree

import android.app.Activity
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.TextView
import com.texure.bridge.model.TreeNode
import java.util.concurrent.atomic.AtomicLong

class BridgeTreeExtractor {

    private val revCounter = AtomicLong(1)

    fun getRev(): Long = revCounter.get()

    fun bumpRev(): Long = revCounter.incrementAndGet()

    fun extractTree(
        activity: Activity?,
        subtreeId: String? = null,
        maxDepth: Int = DEFAULT_MAX_DEPTH
    ): ExtractedTree {
        if (activity == null) {
            return ExtractedTree(
                rev = revCounter.get(),
                window = "none",
                nodes = emptyList(),
                resolvedViews = emptyList()
            )
        }

        val decorView = activity.window.decorView
        val windowName = "${activity.packageName}/${activity.javaClass.name}"
        val density = activity.resources.displayMetrics.density

        val collectedNodes = mutableListOf<TreeNode>()
        val collectedViews = mutableListOf<View>()

        val rootTarget = if (!subtreeId.isNullOrEmpty()) {
            findViewByTreeId(decorView, subtreeId) ?: return ExtractedTree(
                rev = revCounter.get(),
                window = windowName,
                nodes = emptyList(),
                resolvedViews = emptyList(),
                subtreeNotFound = true
            )
        } else {
            decorView
        }

        // Preserve full ancestry so subtree hashes resolve against full-tree verify (#29 B2).
        val ancestorPath = if (rootTarget === decorView) {
            ArrayList()
        } else {
            ancestorPathTo(decorView, rootTarget)
        }
        val locationScratch = IntArray(2)

        traverseView(
            view = rootTarget,
            currentDepth = 0,
            maxDepth = maxDepth,
            density = density,
            collectedNodes = collectedNodes,
            collectedViews = collectedViews,
            ancestorPath = ancestorPath,
            locationScratch = locationScratch
        )

        return ExtractedTree(
            rev = revCounter.get(),
            window = windowName,
            nodes = collectedNodes,
            resolvedViews = collectedViews
        )
    }

    private fun traverseView(
        view: View,
        currentDepth: Int,
        maxDepth: Int,
        density: Float,
        collectedNodes: MutableList<TreeNode>,
        collectedViews: MutableList<View>,
        ancestorPath: ArrayList<String>,
        locationScratch: IntArray
    ) {
        if (view.visibility != View.VISIBLE || currentDepth > maxDepth) {
            return
        }

        val isInteresting = isNodeInteresting(view)
        val viewGroup = view as? ViewGroup
        val childCount = if (viewGroup != null && currentDepth < maxDepth) viewGroup.childCount else 0
        val needsId = isInteresting || childCount > 0
        val resolvedId = if (needsId) resolveNodeId(view) else null
        val className = if (needsId) view.javaClass.name else ""

        if (isInteresting) {
            view.getLocationOnScreen(locationScratch)
            val xDp = (locationScratch[0] / density).toInt()
            val yDp = (locationScratch[1] / density).toInt()
            val wDp = (view.width / density).toInt()
            val hDp = (view.height / density).toInt()

            val text = when (view) {
                is TextView -> view.text?.toString()?.takeIf { it.isNotBlank() }
                else -> null
            }

            val cd = view.contentDescription?.toString()?.takeIf { it.isNotBlank() }
            val isClickable = view.isClickable
            val isEditable = view is EditText || (view.isFocusable && view.isFocusableInTouchMode)
            val isClipped = if (view is TextView && !text.isNullOrEmpty()) {
                isTextClipped(view)
            } else {
                null
            }

            val treeNode = TreeNode(
                id = resolvedId,
                text = text,
                cd = cd,
                cls = className,
                bounds = listOf(xDp, yDp, wDp, hDp),
                clickable = isClickable,
                editable = isEditable,
                hash = computeSemanticHash(ancestorPath, resolvedId, text, className),
                clipped = isClipped
            )
            collectedNodes.add(treeNode)
            collectedViews.add(view)
        }

        if (viewGroup != null && childCount > 0) {
            ancestorPath.add(resolvedId ?: className)
            try {
                for (i in 0 until childCount) {
                    traverseView(
                        view = viewGroup.getChildAt(i),
                        currentDepth = currentDepth + 1,
                        maxDepth = maxDepth,
                        density = density,
                        collectedNodes = collectedNodes,
                        collectedViews = collectedViews,
                        ancestorPath = ancestorPath,
                        locationScratch = locationScratch
                    )
                }
            } finally {
                ancestorPath.removeAt(ancestorPath.size - 1)
            }
        }
    }

    private fun isNodeInteresting(view: View): Boolean {
        if (view.isClickable) return true
        if (view is EditText) return true
        if (view.isFocusable && view.isFocusableInTouchMode) return true
        if (view.isScrollContainer) return true
        if (view is TextView && !view.text.isNullOrBlank()) return true
        if (!view.contentDescription.isNullOrBlank()) return true
        if (view.tag != null) return true
        return false
    }

    private fun isTextClipped(textView: TextView): Boolean {
        if (textView is android.widget.EditText) return false
        if (textView.text.isNullOrEmpty()) return false
        if (!textView.isLaidOut && (textView.width <= 0 || textView.height <= 0)) return false

        val layout = textView.layout ?: return false

        // 1. Check ellipsis count across lines
        val lineCount = layout.lineCount
        if (lineCount > 0) {
            for (line in 0 until lineCount) {
                if (layout.getEllipsisCount(line) > 0) {
                    return true
                }
            }
        }

        // 2. Check layout bounds vs view available dimensions
        val availableWidth = textView.width - textView.compoundPaddingLeft - textView.compoundPaddingRight
        val availableHeight = textView.height - textView.compoundPaddingTop - textView.compoundPaddingBottom

        // If padding exceeds view dimensions and text is non-empty, text is clipped
        if (availableWidth <= 0 || availableHeight <= 0) {
            return !textView.text.isNullOrEmpty()
        }

        // Check if layout text was truncated by maxLines or shorter than original text
        val viewTextLength = textView.text?.length ?: 0
        if (textView.maxLines in 1 until lineCount || layout.text.length < viewTextLength) {
            return true
        }

        if (lineCount > 0) {
            for (line in 0 until lineCount) {
                // Epsilon tolerance (+0.5f) for subpixel font kerning and rounding
                if (layout.getLineWidth(line) > (availableWidth + 0.5f)) {
                    return true
                }
            }

            val totalTextHeight = layout.getLineBottom(lineCount - 1) - layout.getLineTop(0)
            if (totalTextHeight > (availableHeight + 0.5f)) {
                return true
            }
        }

        return false
    }

    fun resolveNodeId(view: View): String? {
        val tag = view.tag?.toString()?.takeIf { it.isNotBlank() }
        if (tag != null) return tag

        val resId = view.id
        if (resId != View.NO_ID && resId > 0) {
            try {
                val entryName = view.resources.getResourceEntryName(resId)
                if (!entryName.isNullOrBlank()) return entryName
            } catch (_: Exception) {}
        }

        return null
    }

    private fun findViewByTreeId(root: View, targetId: String): View? {
        if (resolveNodeId(root) == targetId) return root
        if (root is ViewGroup) {
            for (i in 0 until root.childCount) {
                val found = findViewByTreeId(root.getChildAt(i), targetId)
                if (found != null) return found
            }
        }
        return null
    }

    /**
     * Ancestor-path prefix (root-first, exclusive of [target]) so subtree
     * hashes match their full-tree counterparts (#29). Walks View parents
     * from [target] up to [decorView]; each segment is tag/resource id or
     * class name, matching `traverseView` childPath construction.
     */
    private fun ancestorPathTo(decorView: View, target: View): ArrayList<String> {
        val segments = ArrayList<String>()
        var current: View? = target.parent as? View
        while (current != null && current !== decorView) {
            segments.add(resolveNodeId(current) ?: current.javaClass.name)
            current = current.parent as? View
        }
        // decorView is the full-tree root; subtree mode needs every ancestor
        // strictly above target, root-first. The chain stops at decorView
        // (exclusive), so the decor segment is always included (direct
        // children of decorView have prefix [seg(decor)]).
        segments.add(resolveNodeId(decorView) ?: decorView.javaClass.name)
        segments.reverse()
        return segments
    }

    companion object {
        const val DEFAULT_MAX_DEPTH = 12

        /**
         * FNV-1a 64-bit semantic hash, hex-encoded (map #36, #29). Inputs are
         * the ancestor path (root-first), the stable tag/resource id, a text
         * snippet, and the class name. Bounds, traversal index, and rev are
         * deliberately excluded: they shift under non-structural updates and
         * would rotate the hash spuriously across runs. Pure Kotlin/JVM
         * arithmetic only; deterministic across runs and processes.
         */
        fun computeSemanticHash(
            ancestorPath: List<String>,
            id: String?,
            text: String?,
            cls: String
        ): String {
            val input = buildString {
                for (i in ancestorPath.indices) {
                    if (i > 0) append('/')
                    append(ancestorPath[i])
                }
                append('\n')
                append(id ?: "")
                append('\n')
                append((text ?: "").trim().take(1024))
                append('\n')
                append(cls)
            }
            var h: Long = -3750763034362895579L // FNV offset basis 14695981039346656037 as signed Long
            val prime: Long = 1099511628211L
            for (b in input.encodeToByteArray()) {
                h = h xor (b.toLong() and 0xFFL)
                h *= prime
            }
            return java.lang.Long.toUnsignedString(h, 16).padStart(16, '0')
        }
    }
}

data class ExtractedTree(
    val rev: Long,
    val window: String,
    val nodes: List<TreeNode>,
    val resolvedViews: List<View>,
    val subtreeNotFound: Boolean = false
)
