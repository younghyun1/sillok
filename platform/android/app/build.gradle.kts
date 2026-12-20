plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Android 17. Keep the NDK linker and both APK manifests at the same API level.
val androidApi = 37
val bridge = rootProject.file("../../target/native/android")
val icons = tasks.register<Sync>("stageAppIcon") {
    from(rootProject.file("../../assets/brand/sillok-512.png"))
    rename { "sillok.png" }
    into(layout.buildDirectory.dir("generated/brand/drawable-nodpi"))
}

// Firebase client identifiers are public. Service credentials belong exclusively to the relay.
fun publicConfig(name: String): String {
    val value = providers.gradleProperty(name).orElse("").get()
    require(value.matches(Regex("[A-Za-z0-9._:-]*"))) { "Invalid Firebase client identifier" }
    return "\"${value}\""
}

android {
    namespace = "dev.cyh.sillok"
    compileSdk {
        version = release(androidApi) { minorApiLevel = 2 }
    }
    ndkVersion = "30.0.16248370"
    defaultConfig {
        applicationId = "dev.cyh.sillok"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        minSdk = androidApi
        targetSdk = androidApi
        versionCode = 2000001
        versionName = "2.0.0-alpha.1"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_21
        targetCompatibility = JavaVersion.VERSION_21
    }
    flavorDimensions += "delivery"
    productFlavors {
        create("standalone") { dimension = "delivery" }
        create("fcm") {
            dimension = "delivery"
            for (name in listOf("FIREBASE_PROJECT", "FIREBASE_APP", "FIREBASE_SENDER", "FIREBASE_API_KEY")) {
                buildConfigField("String", name, publicConfig(name))
            }
        }
    }
    sourceSets.named("main") {
        kotlin.directories.add(bridge.resolve("kotlin").path)
        jniLibs.directories.add(bridge.resolve("jniLibs").path)
        res.directories.add(layout.buildDirectory.dir("generated/brand").get().asFile.path)
    }
    packaging {
        resources.excludes += setOf("META-INF/AL2.0", "META-INF/LGPL2.1")
    }
}

kotlin { jvmToolchain(21) }

tasks.named("preBuild") { dependsOn(icons) }

dependencies {
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.browser:browser:1.10.0")
    implementation("androidx.work:work-runtime-ktx:2.12.0")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("com.google.android.gms:play-services-code-scanner:16.1.0")
    add("fcmImplementation", "com.google.firebase:firebase-messaging:26.0.3")
    add("fcmImplementation", "com.google.firebase:firebase-installations:20.0.1")
    add("fcmImplementation", "org.jetbrains.kotlinx:kotlinx-coroutines-play-services:1.11.0")
    add("fcmImplementation", "com.google.firebase:firebase-common:23.0.0")
}
