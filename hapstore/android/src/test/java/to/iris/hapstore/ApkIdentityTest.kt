package to.iris.hapstore

import org.junit.Assert.*
import org.junit.Test

class ApkIdentityTest {
    private val id = "to.iris.test"
    private val release = ApkRelease(id, "publisher", "2.0", 2, "hash", setOf("new"), "https://example.test/a")
    private val apk = ApkIdentity(id, 2, setOf("new"), setOf("old", "new"))

    private val external = DeviceApp(id, "Example", "1.0", 1, null, true,
        setOf("new"), "another.store", 100, 200)

    @Test fun adoptingAnExternalAppRequiresExplicitConsentAndAllCurrentSigners() {
        assertNull(external.adoptionProblem(release, consent = true))
        assertNotNull(external.adoptionProblem(release, consent = false))
        for (different in listOf(
            release.copy(packageId = "another.app"), release.copy(certificates = emptySet()),
            release.copy(certificates = setOf("other")), release.copy(certificates = setOf("new", "other")),
        )) {
            assertNotNull(external.adoptionProblem(different, consent = true))
        }
    }

    @Test fun reviewedInstallBecomesStaleWhenIdentityOrProvenanceChanges() {
        for (changed in listOf(
            external.copy(packageId = "another.app"), external.copy(versionCode = 2),
            external.copy(publisher = "previously adopted"), external.copy(certificates = setOf("other")),
            external.copy(installerPackage = "new.store"), external.copy(firstInstallTime = 101),
            external.copy(lastUpdateTime = 201),
        )) {
            assertFalse(external.sameInstallation(changed))
        }
        assertTrue(external.sameInstallation(external.copy(label = "Localized label")))
    }

    @Test fun requiresPackageVersionAndExactCurrentSignerSet() {
        apk.verify(release, null)
        for (different in listOf(
            release.copy(packageId = "to.iris.other"), release.copy(versionCode = 1),
            release.copy(certificates = emptySet()), release.copy(certificates = setOf("old")),
            release.copy(certificates = setOf("old", "new")),
        )) {
            assertThrows(IllegalArgumentException::class.java) { apk.verify(different, null) }
        }
        assertThrows(IllegalArgumentException::class.java) {
            apk.copy(certificates = emptySet()).verify(release.copy(certificates = emptySet()), null)
        }
    }

    @Test fun acceptsSingleSignerRotationOnlyInForwardDirection() {
        val installed = ApkIdentity(id, 1, setOf("old"), setOf("old"))
        apk.verify(release, installed)
        assertFalse(installed.continues(apk.certificates))
        assertThrows(IllegalArgumentException::class.java) {
            apk.verify(release, installed.copy(certificates = setOf("unrelated")))
        }
    }

    @Test fun multipleSignersMustMatchAsASet() {
        val dual = apk.copy(certificates = setOf("first", "second"), history = emptySet())
        assertTrue(dual.continues(setOf("second", "first")))
        assertFalse(dual.continues(setOf("first")))
        assertFalse(apk.continues(setOf("old", "new")))
        assertFalse(apk.continues(emptySet()))
    }

    @Test fun selfUpdateRequiresPinnedPublisher() {
        val selfPkg = "to.iris.hapstore"
        val owner = "336f319763657d6b0e65a5b5876719e8c8dcdcf9396852be71ee26b73368b29b"
        assertNull(selfUpdateBlockReason(selfPkg, selfPkg, owner, owner))
        assertNotNull(selfUpdateBlockReason(selfPkg, selfPkg, owner, "other"))
        assertNotNull(selfUpdateBlockReason(selfPkg, selfPkg, "", owner))
        assertNull(selfUpdateBlockReason("to.iris.market", selfPkg, owner, "other"))
    }

    @Test fun browseRankingPrioritizesFeaturedAndInNetworkApps() {
        val featured = Catalog.FEATURED_PUBLISHER
        val friend = "11".repeat(32)
        val stranger = "22".repeat(32)
        val muted = "33".repeat(32)
        val apps = listOf(
            CatalogApp("com.muted.app", muted, "Muted", "", createdAt = 500),
            CatalogApp("com.stranger.new", stranger, "Stranger New", "", createdAt = 400),
            CatalogApp("com.friend.app", friend, "Friend App", "", createdAt = 200),
            CatalogApp("to.iris.market", featured, "Iris Market", "", createdAt = 100),
        )
        val socials = mapOf(
            featured to SocialStatus(distance = 0, isRoot = true),
            friend to SocialStatus(distance = 1, followedByFriends = 3),
            muted to SocialStatus(distance = 1, muted = true),
        )
        val ranked = rankBrowseApps(apps, socials, featured)
        assertEquals(
            listOf("to.iris.market", "com.friend.app", "com.stranger.new", "com.muted.app"),
            ranked.map { it.packageId },
        )
    }
}
