plugins {
    java
    id("org.jetbrains.intellij.platform") version "2.20.1"
}

version = "0.1.0"

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

dependencies {
    intellijPlatform {
        // The oldest version we support; the plugin only uses the open source platform.
        intellijIdeaCommunity("2024.3.6")
        bundledPlugin("org.jetbrains.plugins.terminal")
        testFramework(org.jetbrains.intellij.platform.gradle.TestFrameworkType.Platform)
        pluginVerifier()
    }
    testImplementation("junit:junit:4.13.2")
}

java { toolchain { languageVersion = JavaLanguageVersion.of(21) } }

intellijPlatform {
    buildSearchableOptions = false
    instrumentCode = false
    pluginConfiguration {
        ideaVersion {
            sinceBuild = "243"
            untilBuild = provider { null }
        }
    }
    pluginVerification {
        ides {
            create(org.jetbrains.intellij.platform.gradle.IntelliJPlatformType.IntellijIdea, "2026.3.2")
        }
    }
}

tasks.test {
    // Set to the real program to run the test that needs it.
    environment("BOXVM_TEST_BIN", providers.gradleProperty("boxvm").getOrElse(""))
}
