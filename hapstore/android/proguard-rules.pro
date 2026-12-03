# Keep JNI entry points exported by libhapstore_catalog.so.
-keep class to.iris.hapstore.CatalogNative {
    static native <methods>;
}
