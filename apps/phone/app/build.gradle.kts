import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Ключ подписи лежит вне git: файл signing.properties (storeFile, storePassword, keyAlias, keyPassword), путь — в MIMI_PHONE_KEY.
// Без него release собирается неподписанным
val signing = Properties().apply {
    val f = File(System.getenv("MIMI_PHONE_KEY") ?: "D:/MimiOS-key/phone/signing.properties")
    if (f.exists()) f.inputStream().use { load(it) }
}

android {
    namespace = "app.mimios.phone"
    buildToolsVersion = "37.0.0"
    compileSdk { version = release(37) { minorApiLevel = 2 } }

    defaultConfig {
        applicationId = "app.mimios.phone"
        minSdk = 31
        // с 37 понадобится разрешение ACCESS_LOCAL_NETWORK: до него хватает INTERNET
        targetSdk = 36
        versionCode = 3
        versionName = "1.1.1"
        androidResources { localeFilters += "ru" }
    }
    signingConfigs {
        if (signing.containsKey("storeFile")) create("release") {
            storeFile = file(signing.getProperty("storeFile"))
            storePassword = signing.getProperty("storePassword")
            keyAlias = signing.getProperty("keyAlias")
            keyPassword = signing.getProperty("keyPassword")
        }
    }
    buildTypes {
        release {
            // номер коммита внутрь APK не кладём
            vcsInfo.include = false
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release")
        }
    }
    buildFeatures { compose = true; buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    // список библиотек внутрь APK не кладём
    dependenciesInfo { includeInApk = false; includeInBundle = false }
    packaging { resources.excludes += "/META-INF/{AL2.0,LGPL2.1}" }
    testOptions {
        unitTests.isIncludeAndroidResources = true
        unitTests.all {
            it.maxHeapSize = "2g"
            it.systemProperty("mimi.vectors", rootProject.file("vectors.txt").path)
            // настоящий Mimi.exe для проверки связи на 127.0.0.1, посредник (npx wrangler dev или настоящий) и папка для картинок экранов; без них эти проверки пропускаются
            listOf("MIMI_EXE", "MIMI_SHOTS", "MIMI_RELAY").forEach { n -> System.getenv(n)?.let { v -> it.environment(n, v); it.inputs.property(n, v) } }
        }
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.animation:animation")
    implementation("androidx.compose.material:material-icons-extended:1.7.8")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    implementation("com.google.zxing:core:3.5.4")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.13.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.robolectric:robolectric:4.18.1")
    testImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")
}
