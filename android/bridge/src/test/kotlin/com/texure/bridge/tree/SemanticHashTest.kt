package com.texure.bridge.tree

import android.app.Activity
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/**
 * Map #36 #29: stable semantic node hashes.
 *
 * A node's `hash` is deterministic (FNV-1a 64 over ancestor path, stable
 * tag/resource id, text snippet, class name): identical re-extractions and
 * rev bumps reproduce it, non-structural updates elsewhere leave it alone,
 * and the node's own identity change (text/id/class/ancestry) rotates it.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SemanticHashTest {

    private lateinit var activity: Activity
    private lateinit var testButton: Button
    private lateinit var testInput: EditText
    private lateinit var layout: LinearLayout

    @Before
    fun setUp() {
        activity = Robolectric.buildActivity(Activity::class.java).setup().get()
        layout = LinearLayout(activity)

        testButton = Button(activity).apply {
            id = 101
            text = "Click Me"
            contentDescription = "Test button"
        }
        testInput = EditText(activity).apply {
            id = 102
        }
        testInput.setText("hello")

        layout.addView(testButton)
        layout.addView(testInput)
        activity.setContentView(layout)
        layout.measure(
            android.view.View.MeasureSpec.makeMeasureSpec(1080, android.view.View.MeasureSpec.EXACTLY),
            android.view.View.MeasureSpec.makeMeasureSpec(1920, android.view.View.MeasureSpec.EXACTLY)
        )
        layout.layout(0, 0, 1080, 1920)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
    }

    private fun hashOf(tree: ExtractedTree, text: String): String {
        val node = tree.nodes.firstOrNull { it.text == text }
            ?: error("no node with text $text: ${tree.nodes.map { it.text }}")
        return node.hash ?: error("node $text has no hash")
    }

    @Test
    fun everyInterestingNodeCarriesWellFormedHash() {
        val tree = BridgeTreeExtractor().extractTree(activity)
        assertTrue("expected nodes", tree.nodes.size >= 2)
        for (node in tree.nodes) {
            val hash = node.hash
            assertTrue(
                "hash must be 16-char lowercase hex, was $hash",
                hash != null && hash.matches(Regex("[0-9a-f]{16}"))
            )
        }
    }

    @Test
    fun hashStableAcrossIdenticalExtractionsAndRevBumps() {
        val extractor = BridgeTreeExtractor()
        val first = extractor.extractTree(activity)
        val second = extractor.extractTree(activity)
        assertEquals(hashOf(first, "Click Me"), hashOf(second, "Click Me"))

        extractor.bumpRev()
        val afterBump = extractor.extractTree(activity)
        assertNotEquals(first.rev, afterBump.rev)
        assertEquals(hashOf(first, "Click Me"), hashOf(afterBump, "Click Me"))
    }

    @Test
    fun hashStableAcrossNonStructuralTextTweakElsewhere() {
        val extractor = BridgeTreeExtractor()
        val before = extractor.extractTree(activity)
        val inputHashBefore = hashOf(before, "hello")

        // Non-structural update: tweak the OTHER node's text.
        testButton.text = "Click Me Renamed"
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
        val after = extractor.extractTree(activity)

        assertEquals(inputHashBefore, hashOf(after, "hello"))
    }

    @Test
    fun hashChangesOnOwnTextChange() {
        val extractor = BridgeTreeExtractor()
        val before = extractor.extractTree(activity)
        val hashBefore = hashOf(before, "Click Me")

        testButton.text = "Click Me Renamed"
        org.robolectric.shadows.ShadowLooper.idleMainLooper()
        val after = extractor.extractTree(activity)

        val hashAfter = hashOf(after, "Click Me Renamed")
        assertNotEquals(hashBefore, hashAfter)
    }

    @Test
    fun hashIdenticalForSubtreeQuery() {
        // Tag must be set before BOTH extractions or the ancestor segment changes.
        layout.tag = "my_container"
        org.robolectric.shadows.ShadowLooper.idleMainLooper()

        val extractor = BridgeTreeExtractor()
        val full = extractor.extractTree(activity)
        val fullHash = hashOf(full, "Click Me")

        // Subtree query returns the same node with a different traversal root;
        // its hash must still equal the full-tree hash so /tap by hash resolves.
        val subtree = extractor.extractTree(activity, subtreeId = "my_container")
        assertEquals(fullHash, hashOf(subtree, "Click Me"))
    }

    @Test
    fun hashChangesWhenAncestryChanges() {
        val extractor = BridgeTreeExtractor()
        val before = extractor.extractTree(activity)
        val hashBefore = hashOf(before, "hello")

        // Re-parent the input under a differently-identified container.
        layout.removeView(testInput)
        val otherContainer = LinearLayout(activity).apply {
            id = 201
            tag = "other_container"
        }
        layout.addView(otherContainer)
        otherContainer.addView(testInput)
        layout.measure(
            android.view.View.MeasureSpec.makeMeasureSpec(1080, android.view.View.MeasureSpec.EXACTLY),
            android.view.View.MeasureSpec.makeMeasureSpec(1920, android.view.View.MeasureSpec.EXACTLY)
        )
        layout.layout(0, 0, 1080, 1920)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()

        val after = extractor.extractTree(activity)
        val hashAfter = hashOf(after, "hello")
        assertNotEquals(hashBefore, hashAfter)
    }

    @Test
    fun hashAndJsonIdenticalAcrossNestedSiblingsAndSubtrees() {
        val root = LinearLayout(activity).apply { tag = "root_shell" }

        val branchA = LinearLayout(activity).apply {
            tag = "branch_a"
            isClickable = true
        }
        val nestedA = LinearLayout(activity).apply { tag = "nested_a" }
        val deepA = LinearLayout(activity).apply {
            tag = "deep_a"
            isClickable = true
        }
        val sharedTextA = Button(activity).apply {
            tag = "action_btn"
            text = "Shared Label"
        }
        val emptyGroup = LinearLayout(activity).apply { tag = "empty_group" }
        deepA.addView(sharedTextA)
        nestedA.addView(deepA)
        nestedA.addView(emptyGroup)
        branchA.addView(nestedA)

        val branchB = LinearLayout(activity).apply { tag = "branch_b" }
        val sharedTextB = Button(activity).apply {
            tag = "action_btn"
            text = "Shared Label"
        }
        branchB.addView(sharedTextB)

        val trailingLeaf = Button(activity).apply {
            tag = "trailing_leaf"
            text = "After Branches"
        }

        root.addView(branchA)
        root.addView(branchB)
        root.addView(trailingLeaf)
        activity.setContentView(root)
        root.measure(
            android.view.View.MeasureSpec.makeMeasureSpec(1080, android.view.View.MeasureSpec.EXACTLY),
            android.view.View.MeasureSpec.makeMeasureSpec(1920, android.view.View.MeasureSpec.EXACTLY)
        )
        root.layout(0, 0, 1080, 1920)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()

        val extractor = BridgeTreeExtractor()
        val full = extractor.extractTree(activity)

        // Two identically tagged/labeled buttons in sibling branches must differ
        // strictly because their pushed/popped ancestor paths differ.
        val sharedNodes = full.nodes.filter { it.text == "Shared Label" }
        assertEquals(2, sharedNodes.size)
        assertNotEquals(sharedNodes[0].hash, sharedNodes[1].hash)

        // Verify trailing leaf hash against independent joinToString("/") reference
        // to prove push/pop left no leaked segments from branchA or branchB.
        val decor = activity.window.decorView
        val rootPath = buildList {
            var cur: android.view.View? = root.parent as? android.view.View
            val middle = mutableListOf<String>()
            while (cur != null && cur !== decor) {
                middle.add(extractor.resolveNodeId(cur) ?: cur.javaClass.name)
                cur = cur.parent as? android.view.View
            }
            middle.reverse()
            add(extractor.resolveNodeId(decor) ?: decor.javaClass.name)
            addAll(middle)
            add("root_shell")
        }
        val expectedTrailingHash = referenceHash(
            ancestorPath = rootPath,
            id = "trailing_leaf",
            text = "After Branches",
            cls = Button::class.java.name
        )
        assertEquals(expectedTrailingHash, hashOf(full, "After Branches"))

        val expectedDeepHash = referenceHash(
            ancestorPath = rootPath + listOf("branch_a", "nested_a", "deep_a"),
            id = "action_btn",
            text = "Shared Label",
            cls = Button::class.java.name
        )
        assertEquals(expectedDeepHash, sharedNodes[0].hash)

        // Subtree extraction from deep_a and nested_a must preserve exact JSON
        // (id, text, cd, cls, bounds, clickable, editable, hash, clipped).
        val nestedSubtree = extractor.extractTree(activity, subtreeId = "nested_a")
        val fullByIdAndHash = full.nodes.associateBy { it.hash }
        // nested_a, deep_a, action_btn, and tagged empty_group are all interesting.
        assertEquals(4, nestedSubtree.nodes.size)
        for (node in nestedSubtree.nodes) {
            val match = fullByIdAndHash[node.hash]
            assertTrue("subtree node missing from full tree: $node", match != null)
            assertEquals(match!!.toJson().toString(), node.toJson().toString())
        }

        val deepSubtree = extractor.extractTree(activity, subtreeId = "deep_a")
        assertEquals(2, deepSubtree.nodes.size)
        assertEquals(expectedDeepHash, deepSubtree.nodes[1].hash)
        assertEquals(sharedNodes[0].toJson().toString(), deepSubtree.nodes[1].toJson().toString())

        // Subtree root at depth 0 with maxDepth = 0 includes only the root itself.
        val depthZero = extractor.extractTree(activity, subtreeId = "deep_a", maxDepth = 0)
        assertEquals(1, depthZero.nodes.size)
        assertEquals("deep_a", depthZero.nodes[0].id)
        assertEquals(fullByIdAndHash[depthZero.nodes[0].hash]!!.toJson().toString(), depthZero.nodes[0].toJson().toString())
    }

    @Test
    fun resolveNodeIdCalledOncePerInterestingViewGroup() {
        var tagReads = 0
        val clickableCard = object : LinearLayout(activity) {
            override fun getTag(): Any? {
                tagReads++
                return super.getTag()
            }
        }.apply {
            isClickable = true
            tag = "clickable_card"
        }
        clickableCard.addView(Button(activity).apply { text = "Inside" })
        layout.addView(clickableCard)
        layout.measure(
            android.view.View.MeasureSpec.makeMeasureSpec(1080, android.view.View.MeasureSpec.EXACTLY),
            android.view.View.MeasureSpec.makeMeasureSpec(1920, android.view.View.MeasureSpec.EXACTLY)
        )
        layout.layout(0, 0, 1080, 1920)
        org.robolectric.shadows.ShadowLooper.idleMainLooper()

        tagReads = 0
        val tree = BridgeTreeExtractor().extractTree(activity)
        assertTrue(tree.nodes.any { it.id == "clickable_card" })
        assertEquals("resolveNodeId should read tag once for an interesting ViewGroup", 1, tagReads)
    }

    @Test
    fun computeSemanticHashMatchesReferenceAcrossEdgeInputs() {
        val longUnicode = "🚀 café ".repeat(250)
        val cases = listOf(
            Triple(emptyList<String>(), null, null),
            Triple(listOf("decor"), "btn_ok", "  OK  "),
            Triple(listOf("decor", "root", "card"), null, longUnicode),
            Triple(listOf("a", "b", "c", "d"), "id_1", "")
        )
        for ((path, id, text) in cases) {
            assertEquals(
                referenceHash(path, id, text, Button::class.java.name),
                BridgeTreeExtractor.computeSemanticHash(path, id, text, Button::class.java.name)
            )
        }
    }

    private fun referenceHash(
        ancestorPath: List<String>,
        id: String?,
        text: String?,
        cls: String
    ): String {
        val input = ancestorPath.joinToString("/") + "\n" +
            (id ?: "") + "\n" +
            (text ?: "").trim().take(1024) + "\n" +
            cls
        var h: Long = -3750763034362895579L
        val prime = 1099511628211L
        for (b in input.encodeToByteArray()) {
            h = h xor (b.toLong() and 0xFFL)
            h *= prime
        }
        return java.lang.Long.toUnsignedString(h, 16).padStart(16, '0')
    }
}
