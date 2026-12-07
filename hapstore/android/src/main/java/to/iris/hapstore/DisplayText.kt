package to.iris.hapstore

// Remote listings, profiles and installed APKs can all use machine identifiers as their labels.
private val machineIdentifier = Regex(
    """(?i)(?:[0-9a-f]{24,}|(?:npub|nprofile|nevent|note|naddr|nsec|nhash)1[0-9a-z]{12,}|\b[0-9]{1,6}:[0-9a-f]{12,}|\b(?:com|org|dev|io|net|to|app)\.[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)*\b|\b[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*){2,}\b|\b(?:https?|wss?|nostr)://|\b(?:java|android)\.[a-z]|(?:0x|#)[0-9a-f]{3,}\b)"""
)

internal fun String?.displayText(packageId: String = ""): String? {
    val value = this?.trim()?.takeIf { it.isNotBlank() } ?: return null
    if ((packageId.isNotEmpty() && value.contains(packageId, ignoreCase = true)) || machineIdentifier.containsMatchIn(value)) return null
    if (value.any { it in '\u202a'..'\u202e' || it in '\u2066'..'\u2069' || (it.isISOControl() && it !in "\r\n\t") }) return null
    return value
}
