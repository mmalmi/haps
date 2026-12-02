package to.iris.hapstore

import org.junit.Assert.*
import org.junit.Test

class ApkIdentityTest {
    private val id = "to.iris.test"
    private val release = ApkRelease(id, "publisher", "2.0", 2, "hash", setOf("new"), "https://example.test/a")
    private val apk = ApkIdentity(id, 2, setOf("new"), setOf("old", "new"))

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
}
