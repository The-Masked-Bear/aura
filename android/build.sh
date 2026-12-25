#!/usr/bin/env bash
set -euo pipefail

# Reproducible, zero-Maven, zero-crates.io APK builder for AURA Android.
# Produces signed 16 KB page-aligned (Android 15/16 ready) universal APK:
#   arm64-v8a + armeabi-v7a + x86_64

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
JNI_DIR="$SCRIPT_DIR/aura-jni"
APP_DIR="$SCRIPT_DIR/app"
BUILD_DIR="$SCRIPT_DIR/build"
APP_VERSION="$(sed -n 's/.*android:versionName="\([^"]*\)".*/\1/p' "$APP_DIR/AndroidManifest.xml" | head -n 1)"
APP_VERSION="${APP_VERSION:-0.2.7}"
OUT_APK="$REPO_ROOT/dist/aura-android-v${APP_VERSION}.apk"

ANDROID_HOME="${ANDROID_HOME:-/opt/android-sdk}"
NDK_DIR="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/27.2.12479018}"
BUILD_TOOLS="$ANDROID_HOME/build-tools/35.0.0"
ANDROID_JAR="$ANDROID_HOME/platforms/android-35/android.jar"
NDK_BIN="$NDK_DIR/toolchains/llvm/prebuilt/linux-x86_64/bin"
API_LEVEL=26

KEYSTORE="${AURA_KEYSTORE:-$HOME/.android/aura-debug.keystore}"
KEY_ALIAS="${AURA_KEY_ALIAS:-auradev}"
KEY_PASS="${AURA_KEY_PASS:-android}"

echo "==> Checking toolchain..."
for tool in cargo rustc java javac keytool zip python3; do
  command -v "$tool" >/dev/null || { echo "Missing tool: $tool"; exit 1; }
done
[[ -f "$ANDROID_JAR" ]] || { echo "Missing $ANDROID_JAR"; exit 1; }
[[ -d "$NDK_BIN" ]] || { echo "Missing NDK toolchain at $NDK_BIN"; exit 1; }

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR"/{gen,classes,dex,apk/lib,res_flat} "$REPO_ROOT/dist"

# 1. Cross-compile Rust staticlib + link jni_bridge.c into a single 16KB-aligned libaura_jni.so per ABI
build_abi() {
  local RUST_TARGET="$1"
  local ABI="$2"
  local CLANG="$3"
  local PAGE_FLAG="$4"

  echo "==> Building Rust aura-jni for $ABI ($RUST_TARGET)..."
  RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
    cargo build --release --manifest-path "$JNI_DIR/Cargo.toml" --target "$RUST_TARGET"

  local LIB_A="$JNI_DIR/target/$RUST_TARGET/release/libaura_jni.a"
  local OUT_SO="$BUILD_DIR/apk/lib/$ABI/libaura_jni.so"
  mkdir -p "$(dirname "$OUT_SO")"

  echo "==> Linking $ABI/libaura_jni.so with NDK clang..."
  "$CLANG" -shared -O3 -fPIC -Wall -Wextra \
    $PAGE_FLAG \
    -Wl,-soname,libaura_jni.so \
    -Wl,--gc-sections \
    -Wl,--exclude-libs,ALL \
    "$JNI_DIR/jni_bridge.c" \
    -Wl,--whole-archive "$LIB_A" -Wl,--no-whole-archive \
    -llog -lm -ldl -lc \
    -o "$OUT_SO"

  # Strip unneeded symbols while keeping JNI exports
  "$NDK_BIN/llvm-strip" --strip-unneeded "$OUT_SO"
  ls -lh "$OUT_SO"
}

build_abi "aarch64-linux-android"   "arm64-v8a"   "$NDK_BIN/aarch64-linux-android${API_LEVEL}-clang"   "-Wl,-z,max-page-size=16384"
build_abi "armv7-linux-androideabi" "armeabi-v7a" "$NDK_BIN/armv7a-linux-androideabi${API_LEVEL}-clang" "-Wl,-z,max-page-size=16384"
build_abi "x86_64-linux-android"    "x86_64"      "$NDK_BIN/x86_64-linux-android${API_LEVEL}-clang"    "-Wl,-z,max-page-size=16384"

# 2. Compile resources with aapt2
echo "==> Compiling Android resources (aapt2)..."
"$BUILD_TOOLS/aapt2" compile --dir "$APP_DIR/res" -o "$BUILD_DIR/res_flat/res.zip"
"$BUILD_TOOLS/aapt2" link \
  --auto-add-overlay \
  -I "$ANDROID_JAR" \
  --manifest "$APP_DIR/AndroidManifest.xml" \
  --java "$BUILD_DIR/gen" \
  --min-sdk-version "$API_LEVEL" \
  --target-sdk-version 35 \
  -o "$BUILD_DIR/base.apk" \
  "$BUILD_DIR/res_flat/res.zip"

# 3. Compile Java sources
echo "==> Compiling Java sources (javac --release 11)..."
JAVA_FILES=$(find "$APP_DIR/src" "$BUILD_DIR/gen" -name "*.java" | sort)
javac --release 11 -Xlint:deprecation -classpath "$ANDROID_JAR" -d "$BUILD_DIR/classes" $JAVA_FILES

# 4. Dex bytecode with d8
echo "==> Dexing bytecode (d8)..."
CLASS_FILES=$(find "$BUILD_DIR/classes" -name "*.class" | sort)
"$BUILD_TOOLS/d8" --release --min-api "$API_LEVEL" --lib "$ANDROID_JAR" --output "$BUILD_DIR/dex" $CLASS_FILES

# 5. Assemble APK (classes.dex + uncompressed native libs for extractNativeLibs=false + 16KB page alignment)
echo "==> Packaging APK..."
cp "$BUILD_DIR/base.apk" "$BUILD_DIR/unaligned.apk"
(cd "$BUILD_DIR/dex" && zip -q -r "$BUILD_DIR/unaligned.apk" classes*.dex)
(cd "$BUILD_DIR/apk" && zip -q -0 -r "$BUILD_DIR/unaligned.apk" lib/)

echo "==> Aligning APK to 16 KB page boundary (zipalign -P 16)..."
"$BUILD_TOOLS/zipalign" -P 16 -f -v 4 "$BUILD_DIR/unaligned.apk" "$BUILD_DIR/aligned.apk" | tail -n 10

# 6. Sign APK (create persistent local keystore if absent — never commit keystore to git!)
if [[ ! -f "$KEYSTORE" ]]; then
  echo "==> Generating signing keystore at $KEYSTORE..."
  mkdir -p "$(dirname "$KEYSTORE")"
  keytool -genkeypair -v \
    -keystore "$KEYSTORE" \
    -alias "$KEY_ALIAS" \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -storepass "$KEY_PASS" -keypass "$KEY_PASS" \
    -dname "CN=The-Masked-Bear, OU=AURA Audio, O=Open Source, C=IN"
fi

echo "==> Signing APK (v1 + v2 + v3)..."
"$BUILD_TOOLS/apksigner" sign \
  --ks "$KEYSTORE" \
  --ks-key-alias "$KEY_ALIAS" \
  --ks-pass "pass:$KEY_PASS" \
  --key-pass "pass:$KEY_PASS" \
  --v1-signing-enabled true \
  --v2-signing-enabled true \
  --v3-signing-enabled true \
  --out "$OUT_APK" \
  "$BUILD_DIR/aligned.apk"

echo "==> Verifying APK signature..."
"$BUILD_TOOLS/apksigner" verify --verbose "$OUT_APK"
echo "==> APK ready: $OUT_APK"
ls -lh "$OUT_APK"
