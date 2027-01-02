plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "com.conduit.companion"
    compileSdk = 35

    defaultConfig {
        applicationId = "com.conduit.companion"
        minSdk = 28
        targetSdk = 35
        // Release builds pass -PconduitVersionCode=<yyyymmddN> -PconduitVersionName=<yyyy.mm.dd[.N]>.
        versionCode = (project.findProperty("conduitVersionCode") as String?)?.toInt() ?: 1
        versionName = (project.findProperty("conduitVersionName") as String?) ?: "0.1.0"
        // Task 16: the UI is English only; keep only default and "en" strings from libraries.
        // AGP 8.7.3 has no androidResources.localeFilters (added in 8.8), so use the older form.
        @Suppress("DEPRECATION")
        resourceConfigurations += "en"
    }

    // The one permanent key of the published builds; release.yml hands it over from GitHub's secrets. An update
    // only installs over a build with the same key. Everywhere else `optimized` keeps this computer's debug key.
    val releaseKey = System.getenv("CONDUIT_KEYSTORE")?.takeIf { it.isNotEmpty() }
    if (releaseKey != null) {
        signingConfigs.create("published") {
            storeFile = file(releaseKey)
            storePassword = System.getenv("CONDUIT_KEYSTORE_PASSWORD")
            keyAlias = "conduit"
            keyPassword = System.getenv("CONDUIT_KEYSTORE_PASSWORD")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            // Task 16: drop resources R8 left unreferenced. Every ABI stays: many cheap phones run a 32-bit
            // Android and refuse an app without one for them; the one small library costs 40 KB in all.
            // `optimized` repeats isShrinkResources: initWith does not copy it.
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
        // Release code (R8, not debuggable, ART-compiled Compose) signed with the local debug key,
        // so it installs over a debug build without losing pairing. Use it to judge smoothness:
        // debug builds run Compose through the interpreter/JIT and stutter.
        create("optimized") {
            initWith(getByName("release"))
            isShrinkResources = true
            signingConfig = signingConfigs.findByName("published") ?: signingConfigs.getByName("debug")
            matchingFallbacks += listOf("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions { jvmTarget = "17" }
    buildFeatures { compose = true }
    // A call newer than the oldest phone we support crashes there: no APK is built with one.
    lint { fatal += "NewApi" }
}

// Audit F-03: R8 must not remove anything from ShellContext (hidden ContentResolver hooks the
// framework calls by name). Fail the minified build if usage.txt lists any of it.
listOf("Optimized", "Release").forEach { variant ->
    val usage = layout.buildDirectory.file("outputs/mapping/${variant.lowercase()}/usage.txt")
    tasks.configureEach {
        if (name == "minify${variant}WithR8") {
            doLast {
                val file = usage.get().asFile
                if (file.exists()) {
                    val hits = file.readLines().count { it.contains("ShellContext") }
                    if (hits != 0) throw GradleException("R8 removed $hits ShellContext member(s); see ${file.path}")
                }
            }
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.appcompat:appcompat:1.7.0")
    implementation("com.google.android.material:material:1.12.0")
    implementation("com.google.zxing:core:3.5.3")

    // PixelOS companion UI (matches the macOS SwiftUI design system).
    implementation(platform("androidx.compose:compose-bom:2025.04.01"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.animation:animation")
    implementation("androidx.activity:activity-compose:1.10.1")
    // QrPairViewModel (R-77). Already on the classpath through activity-compose; declared because it is imported.
    implementation("androidx.lifecycle:lifecycle-viewmodel:2.8.7")
    // Installs the Compose baseline profiles so first frames are AOT-compiled, not interpreted.
    implementation("androidx.profileinstaller:profileinstaller:1.4.1")
    compileOnly(project(":hidden-stubs"))
    testImplementation("junit:junit:4.13.2")
}
