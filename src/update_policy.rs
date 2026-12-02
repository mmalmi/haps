//! An update requires continuity of publisher and strictly increasing platform version.
//! Identical signed releases can be revalidated separately by callers.
pub fn validate_upgrade<V: Ord>(
    installed_publisher: &str,
    installed_version: &V,
    publisher: &str,
    version: &V,
) -> Result<(), &'static str> {
    if installed_publisher != publisher {
        return Err("the installed release belongs to another publisher");
    }
    if version <= installed_version {
        return Err("refusing downgrade or changed release at the same version");
    }
    Ok(())
}
