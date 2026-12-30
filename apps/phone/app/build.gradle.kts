import java.util.Properties
import org.gradle.process.ExecOperations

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

/** Общая с компьютером часть протокола (apps/link), собирает cargo. Без целей — библиотека этого компьютера, для тестов */
abstract class RustLib @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE) abstract val src: ConfigurableFileCollection
    @get:Input abstract val abis: MapProperty<String, String>
    @get:Internal abstract val crate: DirectoryProperty
    @get:Internal abstract val ndk: DirectoryProperty
    @get:OutputDirectory abstract val out: DirectoryProperty

    private fun cargo(lib: String, to: String, vararg args: String, env: Map<String, String> = emptyMap()) {
        val dir = crate.get().asFile
        // cargo бывает не в PATH
        val cargo = File(System.getProperty("user.home"), ".cargo/bin/cargo.exe").takeIf { it.exists() }?.path ?: "cargo"
        exec.exec { workingDir = dir; environment(env); commandLine(cargo, "build", "--release", "--locked", "--target-dir", "target", *args) }
        dir.resolve("target/$lib").copyTo(out.get().asFile.resolve(to), true)
    }
    @TaskAction fun build() {
        if (abis.get().isEmpty()) cargo("release/mimi_phone.dll", "mimi_phone.dll")
        for ((abi, t) in abis.get()) {
            val cc = ndk.get().asFile.resolve("toolchains/llvm/prebuilt/windows-x86_64/bin/${t.replace("armv7-", "armv7a-")}31-clang.cmd").path
            cargo("$t/release/libmimi_phone.so", "$abi/libmimi_phone.so", "--target", t, env = mapOf("CARGO_TARGET_${t.uppercase().replace('-', '_')}_LINKER" to cc))
        }
    }
}
val rustAbis = mapOf("arm64-v8a" to "aarch64-linux-android", "armeabi-v7a" to "armv7-linux-androideabi", "x86_64" to "x86_64-linux-android")
tasks.withType<RustLib>().configureEach {
    crate = rootProject.file("rust")
    src.from(listOf("rust", "../link").map { fileTree(rootProject.file(it)) { exclude("target") } })
}
val rustHost = tasks.register<RustLib>("rustHost") { out = layout.buildDirectory.dir("rust/host") }
val rustPhone = tasks.register<RustLib>("rustPhone") { abis = rustAbis; ndk = androidComponents.sdkComponents.ndkDirectory; out = layout.buildDirectory.dir("rust/phone") }
androidComponents { onVariants { it.sources.jniLibs?.addGeneratedSourceDirectory(rustPhone, RustLib::out) } }

android {
    namespace = "app.mimios.phone"
    buildToolsVersion = "37.0.0"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "app.mimios.phone"
        minSdk = 31
        // с 37 понадобится разрешение ACCESS_LOCAL_NETWORK: до него хватает INTERNET
        targetSdk = 36
        versionCode = 5
        versionName = "1.3"
        androidResources { localeFilters += "ru" }
        // без библиотеки на Rust приложение не работает: на другие процессоры оно не встанет
        ndk { abiFilters += rustAbis.keys }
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
            it.dependsOn(rustHost)
            it.systemProperty("java.library.path", layout.buildDirectory.dir("rust/host").get().asFile.path)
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
