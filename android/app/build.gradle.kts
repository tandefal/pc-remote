plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Версию релиза задаёт его тег, код растёт вместе с ней: 1.2.0 — 10200.
val appVersion = providers.gradleProperty("releaseVersion").orElse("1.2.0").get()

android {
    namespace = "dev.pcremote.app"
    compileSdk = 36
    defaultConfig { applicationId = "dev.pcremote.app"; minSdk = 29; targetSdk = 36; versionCode = appVersion.split('.').fold(0) { code, part -> code * 100 + part.toInt() }; versionName = appVersion; testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner" }
    signingConfigs {
        create("release") {
            System.getenv("PCREMOTE_KEYSTORE")?.let { storeFile = file(it) }
            storePassword = System.getenv("PCREMOTE_STORE_PASSWORD")
            keyAlias = "pcremote"
            keyPassword = System.getenv("PCREMOTE_KEY_PASSWORD")
        }
    }
    buildTypes {
        getByName("release") { signingConfig = signingConfigs.getByName("release") }
        // Отладочная сборка подписана другим ключом и ставится рядом с обычной, а не поверх неё.
        getByName("debug") { applicationIdSuffix = ".dev" }
    }
    buildFeatures { compose = true; buildConfig = true }
    packaging { resources.excludes += "/META-INF/{AL2.0,LGPL2.1}" }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    kotlinOptions { jvmTarget = "17" }
}

dependencies {
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    implementation(platform("androidx.compose:compose-bom:2025.12.00"))
    implementation("androidx.activity:activity-compose:1.12.2")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.10.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.10.0")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    debugImplementation("androidx.compose.ui:ui-tooling")
}
