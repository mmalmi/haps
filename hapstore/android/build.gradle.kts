plugins {
    id("com.android.application") version "9.1.0"
    id("org.jetbrains.kotlin.plugin.compose") version "2.1.20"
}

val nativeLibraries = layout.buildDirectory.dir("generated/hapstore-jni")
val buildCatalog by tasks.registering(Exec::class) {
    inputs.files(fileTree("native") { exclude("target/**") }, fileTree("../../src") { include("android_catalog*.rs", "android_catalog/**", "update_policy.rs", "listing_artwork.rs", "profile.rs") })
    outputs.dir(nativeLibraries)
    commandLine("bash", "native/build-android.sh", nativeLibraries.get().asFile)
}

android {
    namespace = "to.iris.hapstore"
    compileSdk = 36
    ndkVersion = "28.2.13676358"
    defaultConfig {
        applicationId = "to.iris.hapstore"
        minSdk = 31
        targetSdk = 36
        versionCode = 5
        versionName = "0.1.4"
        ndk { abiFilters += "arm64-v8a" }
        buildConfigField("String", "CATALOG_RELAY", "\"wss://relay.zapstore.dev\"")
        buildConfigField(
            "String",
            "CATALOG_RELAYS",
            "\"wss://relay.ditto.pub,wss://temp.iris.to,wss://relay.primal.net,wss://relay.snort.social,wss://nos.lol,wss://relay.zapstore.dev\"",
        )
        buildConfigField("String", "FIPS_SEEDS", "\"wss://fips1.iris.to/fips,wss://fips2.iris.to/fips\"")
        buildConfigField("boolean", "FIXTURE_MODE", "false")
        buildConfigField("String", "SELF_PUBLISHER", "\"336f319763657d6b0e65a5b5876719e8c8dcdcf9396852be71ee26b73368b29b\"")
        buildConfigField("String", "SOCIAL_GRAPH_URL", "\"https://appstore.iris.to/socialGraph.bin\"")
        buildConfigField("String", "IMGPROXY_URL", "\"https://imgproxy.iris.to\"")
    }
    androidResources {
        localeFilters += listOf("en")
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
            vcsInfo { include = false }
        }
        debug {
            applicationIdSuffix = ".debug"
            // This loopback relay is for acceptance with a task-owned emulator.
            if (providers.gradleProperty("fixture").orNull == "true") {
                buildConfigField("String", "CATALOG_RELAY", "\"wss://localhost:18448\"")
                buildConfigField("String", "CATALOG_RELAYS", "\"wss://localhost:18448\"")
                buildConfigField("String", "FIPS_SEEDS", "\"\"")
                buildConfigField("boolean", "FIXTURE_MODE", "true")
                buildConfigField("String", "SELF_PUBLISHER", "\"\"")
                buildConfigField("String", "SOCIAL_GRAPH_URL", "\"\"")
                buildConfigField("String", "IMGPROXY_URL", "\"\"")
            }
        }
    }
    packaging {
        dex { useLegacyPackaging = true }
        jniLibs { useLegacyPackaging = true }
        resources {
            excludes += setOf(
                "DebugProbesKt.bin",
                "kotlin/*.kotlin_builtins",
                "kotlin/**/*.kotlin_builtins",
                "META-INF/*.version",
                "META-INF/kotlin-project-structure-metadata.json",
                "META-INF/native-image/**",
            )
        }
    }
    sourceSets.named("main") { jniLibs.srcDir(nativeLibraries.get().asFile) }
    if (providers.gradleProperty("fixture").orNull == "true") {
        sourceSets.named("debug") { res.srcDir(layout.buildDirectory.dir("fixture-res").get().asFile) }
    }
    buildFeatures { compose = true; buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}
tasks.named("preBuild") { dependsOn(buildCatalog) }
dependencyLocking { lockAllConfigurations() }
dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.09.01"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.9.4")
    implementation("androidx.core:core-ktx:1.17.0")
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("com.squareup.okhttp3:okhttp:5.1.0")
    testImplementation("junit:junit:4.13.2")
}
