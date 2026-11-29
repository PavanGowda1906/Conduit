// Compile-only declarations of hidden framework types the shell clipboard agent overrides.
// Never packaged: at runtime the device's own framework classes are used.
plugins { `java-library` }

java {
    sourceCompatibility = JavaVersion.VERSION_17
    targetCompatibility = JavaVersion.VERSION_17
}
