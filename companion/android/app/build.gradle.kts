import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

/** The root of the wezterm repository, which is also the Cargo workspace */
val workspaceDir: File = rootDir.resolve("../..").canonicalFile
val minSdkVersion = 29
val targetAbis: List<String> = providers.gradleProperty("companion.abis").get()
    .split(',').map { it.trim() }.filter { it.isNotEmpty() }

android {
    namespace = "wezterm.companion"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    ndkVersion = "30.0.16248370"

    defaultConfig {
        applicationId = "wezterm.companion"
        minSdk = minSdkVersion
        targetSdk = 37
        versionCode = 2
        versionName = "0.0.2"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        ndk { abiFilters += targetAbis }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    packaging {
        jniLibs {
            // Required for JNA to dlopen the library from the APK
            useLegacyPackaging = false
        }
    }
}

/**
 * Builds the Rust core (companion/core) for each Android ABI with cargo-ndk.
 * The output directory is laid out the way AGP expects jniLibs to be.
 */
abstract class CargoNdkBuild : DefaultTask() {
    @get:Inject abstract val execOps: ExecOperations
    @get:Input abstract val abis: ListProperty<String>
    @get:Input abstract val minSdk: Property<Int>
    @get:Input abstract val crate: Property<String>
    @get:Internal abstract val workspace: DirectoryProperty
    @get:Internal abstract val ndkDirectory: DirectoryProperty
    @get:InputFiles @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val sources: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun build() {
        val out = outputDir.get().asFile
        out.deleteRecursively()
        execOps.exec {
            workingDir = workspace.get().asFile
            environment("ANDROID_NDK_HOME", ndkDirectory.get().asFile.absolutePath)
            commandLine(
                buildList {
                    addAll(listOf("cargo", "ndk"))
                    abis.get().forEach { addAll(listOf("-t", it)) }
                    addAll(listOf("--platform", minSdk.get().toString()))
                    addAll(listOf("-o", out.absolutePath))
                    addAll(listOf("build", "-p", crate.get(), "--lib", "--release"))
                }
            )
        }
    }
}

/** Generates the Kotlin bindings for the Rust core with uniffi-bindgen */
abstract class UniffiBindgen : DefaultTask() {
    @get:Inject abstract val execOps: ExecOperations
    @get:Input abstract val crate: Property<String>
    @get:Input abstract val abi: Property<String>
    @get:Internal abstract val workspace: DirectoryProperty
    @get:InputDirectory @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val libraries: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun generate() {
        val out = outputDir.get().asFile
        out.deleteRecursively()
        val library = libraries.get().asFile.resolve("${abi.get()}/libwezterm_companion_core.so")
        execOps.exec {
            workingDir = workspace.get().asFile
            commandLine(
                "cargo", "run", "--quiet", "-p", crate.get(),
                "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
                "generate", "--library", library.absolutePath,
                "--language", "kotlin", "--no-format",
                "--out-dir", out.absolutePath,
            )
        }
    }
}

/**
 * Copies the terminal font that WezTerm ships (assets/fonts) into an
 * Android resource directory, so the repository keeps a single copy.
 */
abstract class TerminalFonts : DefaultTask() {
    @get:Inject abstract val fsOps: FileSystemOperations
    /** Font files, keyed by the resource name to give each one */
    @get:Input abstract val names: MapProperty<String, String>
    @get:InputDirectory @get:PathSensitive(PathSensitivity.RELATIVE)
    abstract val fontsDir: DirectoryProperty
    @get:OutputDirectory abstract val outputDir: DirectoryProperty

    @TaskAction
    fun copy() {
        fsOps.sync {
            from(fontsDir) { include(names.get().keys) }
            into(outputDir.dir("font"))
            rename { names.get().getValue(it) }
        }
    }
}

val terminalFonts = tasks.register<TerminalFonts>("terminalFonts") {
    description = "Copies the terminal font into the app's resources"
    fontsDir.set(workspaceDir.resolve("assets/fonts"))
    names.set(
        mapOf(
            "JetBrainsMono-Regular.ttf" to "jetbrains_mono_regular.ttf",
            "JetBrainsMono-Bold.ttf" to "jetbrains_mono_bold.ttf",
        )
    )
    outputDir.set(layout.buildDirectory.dir("generated/fonts/res"))
}

val rustSources = fileTree(workspaceDir) {
    include("**/*.rs", "**/Cargo.toml", "Cargo.lock", "companion/core/uniffi.toml")
    exclude("target/**", "companion/android/**", "docs/**", ".git/**")
}

val cargoBuild = tasks.register<CargoNdkBuild>("cargoNdkBuild") {
    description = "Builds the Rust core for Android"
    abis.set(targetAbis)
    minSdk.set(minSdkVersion)
    crate.set("wezterm-companion-core")
    workspace.set(workspaceDir)
    ndkDirectory.set(androidComponents.sdkComponents.ndkDirectory)
    sources.from(rustSources)
    outputDir.set(layout.buildDirectory.dir("rust/jniLibs"))
}

val uniffiBindgen = tasks.register<UniffiBindgen>("uniffiBindgen") {
    description = "Generates Kotlin bindings for the Rust core"
    crate.set("wezterm-companion-core")
    abi.set(targetAbis.first())
    workspace.set(workspaceDir)
    libraries.set(cargoBuild.flatMap { it.outputDir })
    outputDir.set(layout.buildDirectory.dir("generated/uniffi/kotlin"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoBuild, CargoNdkBuild::outputDir)
        variant.sources.kotlin?.addGeneratedSourceDirectory(uniffiBindgen, UniffiBindgen::outputDir)
        variant.sources.res?.addGeneratedSourceDirectory(terminalFonts, TerminalFonts::outputDir)
    }
}

dependencies {
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.service)
    implementation(libs.androidx.lifecycle.process)
    implementation(libs.androidx.navigation.compose)
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.ui)
    implementation(libs.compose.ui.tooling.preview)
    implementation(libs.compose.material3)
    implementation(libs.compose.material.icons.extended)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.kotlinx.serialization.json)
    implementation("${libs.jna.get()}@aar")

    debugImplementation(libs.compose.ui.tooling)
    debugImplementation(libs.compose.ui.test.manifest)

    testImplementation(libs.junit)
    androidTestImplementation(platform(libs.compose.bom))
    androidTestImplementation(libs.compose.ui.test.junit4)
    androidTestImplementation(libs.androidx.test.ext.junit)
    androidTestImplementation(libs.androidx.test.runner)
}
