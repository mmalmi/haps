package to.iris.hapstore

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SocialBadgeTest {
    @Test
    fun badgeVisualMatchesIrisSocialGraphTiers() {
        assertNull(socialBadgeVisual(null))
        assertNull(socialBadgeVisual(SocialStatus(distance = 0, isRoot = true)))
        assertNull(socialBadgeVisual(SocialStatus(distance = 3, followersCount = 12)))

        val direct = socialBadgeVisual(SocialStatus(distance = 1, followedByFriends = 2))!!
        assertEquals(0xFF0A84FFL, direct.colorHex)
        assertEquals(SocialBadgeKind.CHECK, direct.kind)

        val friend = socialBadgeVisual(SocialStatus(distance = 2, followedByFriends = 4))!!
        assertEquals(0xFF8E8E93L, friend.colorHex)
        assertEquals(SocialBadgeKind.CHECK, friend.kind)

        val trusted = socialBadgeVisual(SocialStatus(distance = 2, followedByFriends = 15))!!
        assertEquals(0xFFD4A017L, trusted.colorHex)
        assertEquals(SocialBadgeKind.CHECK, trusted.kind)

        val overmuted = socialBadgeVisual(SocialStatus(distance = 2, followedByFriends = 1, overmuted = true))!!
        assertEquals(0xFFD68B00L, overmuted.colorHex)
        assertEquals(SocialBadgeKind.WARNING, overmuted.kind)

        val muted = socialBadgeVisual(SocialStatus(distance = 1, muted = true))!!
        assertEquals(0xFFFF453AL, muted.colorHex)
        assertEquals(SocialBadgeKind.MUTED, muted.kind)
    }

    @Test
    fun imgproxySigningValidatesOriginAndDisablesInFixtureMode() {
        val url = imgproxyAvatarUrl("https://blossom.primal.net/avatar.jpg", 128, "https://imgproxy.iris.to")
        assertNotNull(url)
        assertTrue(url!!.startsWith("https://imgproxy.iris.to/"))
        assertTrue(url.contains("/rs:fill:128:128/dpr:1/"))
        assertTrue(url.endsWith(".png"))

        assertNull(imgproxyAvatarUrl("http://insecure.example/a.png", 128, "https://imgproxy.iris.to"))
        assertNull(imgproxyAvatarUrl("https://blossom.primal.net/avatar.jpg", 128, ""))
        assertNull(imgproxyAvatarUrl("https://blossom.primal.net/avatar.jpg", 512, "https://imgproxy.iris.to"))
    }

    @Test
    fun displayTextSupportsPublisherProfilesWithoutPackageId() {
        assertEquals("Sirius Business Ltd", "Sirius Business Ltd".displayText())
        assertEquals("Open-source apps.", "Open-source apps.".displayText())
        assertNull("npub1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq".displayText())
        assertNull("to.iris.hapstore".displayText("to.iris.hapstore"))
    }
}
