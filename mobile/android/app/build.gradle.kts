plugins {
  alias(libs.plugins.android.application)
  alias(libs.plugins.kotlin.compose)
  alias(libs.plugins.kotlin.serialization)
  alias(libs.plugins.ktfmt)
}

ktfmt { googleStyle() }

// Release builds take their version and signing key from the environment; see
// `mise run build:android:release` and .github/workflows/android-build.yml.
val domusdVersionName = System.getenv("DOMUSD_VERSION_NAME")?.takeIf { it.isNotBlank() } ?: "0.1.0"
val domusdVersionCode = System.getenv("DOMUSD_VERSION_CODE")?.toIntOrNull() ?: 1
val keystorePath = System.getenv("DOMUSD_KEYSTORE")?.takeIf { it.isNotBlank() }

android {
  namespace = "dev.sargunv.domusd"
  compileSdk { version = release(37) { minorApiLevel = 2 } }

  defaultConfig {
    applicationId = "dev.sargunv.domusd"
    minSdk = 28
    targetSdk = 37
    versionCode = domusdVersionCode
    versionName = domusdVersionName
  }

  signingConfigs {
    if (keystorePath != null) {
      create("release") {
        storeFile = file(keystorePath)
        storePassword = System.getenv("DOMUSD_KEYSTORE_PASSWORD").orEmpty()
        keyAlias = System.getenv("DOMUSD_KEY_ALIAS").orEmpty()
        keyPassword = System.getenv("DOMUSD_KEY_PASSWORD").orEmpty()
      }
    }
  }

  buildTypes {
    release {
      isMinifyEnabled = true
      isShrinkResources = true
      proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
      if (keystorePath != null) signingConfig = signingConfigs.getByName("release")
    }
  }

  buildFeatures { compose = true }

  compileOptions {
    sourceCompatibility = JavaVersion.VERSION_21
    targetCompatibility = JavaVersion.VERSION_21
  }
}

dependencies {
  implementation(project(":api"))

  implementation(libs.androidx.core.ktx)
  implementation(libs.androidx.activity.compose)
  implementation(platform(libs.androidx.compose.bom))
  implementation(libs.androidx.compose.ui)
  implementation(libs.androidx.compose.ui.tooling.preview)
  implementation(libs.androidx.compose.material3)
  implementation(libs.androidx.compose.material3.adaptive.navigation.suite)
  debugImplementation(libs.androidx.compose.ui.tooling)

  implementation(libs.androidx.lifecycle.runtime.compose)
  implementation(libs.androidx.lifecycle.viewmodel.compose)
  implementation(libs.androidx.lifecycle.viewmodel.navigation3)
  implementation(libs.androidx.navigation3.runtime)
  implementation(libs.androidx.navigation3.ui)
  implementation(libs.androidx.datastore.preferences)
  implementation(libs.androidx.browser)
  implementation(libs.markdown.renderer.m3)

  implementation(libs.ktor.client.okhttp)
  implementation(libs.ktor.client.content.negotiation)
  implementation(libs.ktor.serialization.kotlinx.json)

  testImplementation(libs.junit)
}
