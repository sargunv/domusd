# kotlinx.serialization ships rules for its own runtime. These keep the
# serializers of the generated API models (mobile/android/api), which reach them
# through their companions.
-keepattributes *Annotation*, InnerClasses
-dontnote kotlinx.serialization.AnnotationsKt
-keep,includedescriptorclasses class dev.sargunv.domusd.api.models.**$$serializer { *; }
-keepclassmembers class dev.sargunv.domusd.api.models.** {
    *** Companion;
}
-keepclasseswithmembers class dev.sargunv.domusd.api.models.** {
    kotlinx.serialization.KSerializer serializer(...);
}

# Ktor finds its engine through a ServiceLoader, which R8 full mode would drop.
-keep class * implements io.ktor.client.HttpClientEngineContainer
