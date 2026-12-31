#!/bin/sh
# Builds Oak's Android app: target/android/oak.apk.
#
#   android/build.sh [--install] [--serial DEVICE] [--plugins DIR] [--emulator]
#
# --install puts it on the device adb names (--serial, else $ANDROID_SERIAL,
# else the only one). --plugins DIR builds the plugins in DIR (a checkout
# with a scripts/build.sh that takes --android) and packs them into the app.
# --emulator builds for a PC's emulator (x86_64) instead of a phone (arm64).
#
# Needs the Android SDK (ANDROID_HOME, else where Android Studio puts it)
# with build-tools, a platform and an NDK, a JDK, and
# `rustup target add aarch64-linux-android`. No Gradle: the Java is a
# few files without a library.
#
# Signed with $OAK_KEYSTORE (password $OAK_KEYSTORE_PASS), else Android's
# debug key. An app signed with another key doesn't install over this one.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
triple=aarch64-linux-android; abi=arm64-v8a; name=oak.apk
install=; plugins=; serial=${ANDROID_SERIAL:-}
while [ $# -gt 0 ]; do
    case $1 in
        --install) install=1 ;;
        --serial) serial=$2; shift ;;
        --emulator) triple=x86_64-linux-android; abi=x86_64; name=oak-emulator.apk ;;
        --plugins) plugins=$(cd "$2" && pwd); shift ;;
        *) echo "android/build.sh: what is $1?" >&2; exit 2 ;;
    esac
    shift
done
newest() { ls -d "$1"/* 2>/dev/null | sort -V | tail -1; }
windows=
case $(uname -s) in
    MINGW*|MSYS*|CYGWIN*) windows=1; sdk=${ANDROID_HOME:-$(cygpath -m "$LOCALAPPDATA")/Android/Sdk}; host=windows-x86_64 ;;
    Darwin) sdk=${ANDROID_HOME:-$HOME/Library/Android/sdk}; host=darwin-x86_64 ;;
    *) sdk=${ANDROID_HOME:-$HOME/Android/Sdk}; host=linux-x86_64 ;;
esac
[ -n "$windows" ] && { sdk=$(cygpath -m "$sdk"); here=$(cygpath -m "$here"); [ -z "$plugins" ] || plugins=$(cygpath -m "$plugins"); }
ndk=${ANDROID_NDK_HOME:-$(newest "$sdk/ndk")}
tools=$(newest "$sdk/build-tools")
jar=$(newest "$sdk/platforms")/android.jar
llvm=$ndk/toolchains/llvm/prebuilt/$host/bin
# (On Windows these are .cmd and .bat files, which sh runs only by name.)
cmd=; bat=
[ -z "$windows" ] || { cmd=.cmd; bat=.bat; }
under=$(echo $triple | tr - _)
export "CC_$under=$llvm/${triple}26-clang$cmd"
export "CXX_$under=$llvm/${triple}26-clang++$cmd"
export "AR_$under=$llvm/llvm-ar${windows:+.exe}"
export "CARGO_TARGET_$(echo $under | tr a-z A-Z)_LINKER=$llvm/${triple}26-clang$cmd"
export OAK_ANDROID_TARGET=$triple

(cd "$here" && cargo build --release --target $triple -p oak-android)

if [ -n "$plugins" ]; then
    sh "$plugins/scripts/build.sh" --release --android
    plugins=$plugins/dist/android
fi

apk=$here/target/android/$name
out=$here/target/android/build
rm -rf "$out"
mkdir -p "$out/classes" "$out/res/mipmap-xxxhdpi" "$out/gen" "$out/pack/lib/$abi"
libs=$out/pack/lib/$abi
built=$here/target/$triple/release
"$llvm/llvm-strip" -o "$libs/liboak.so" "$built/liboak_android.so"
"$llvm/llvm-strip" -o "$libs/liboakrun.so" "$built/oakrun"
[ -z "$plugins" ] || for f in "$plugins"/liboak_plugin_*.so; do "$llvm/llvm-strip" -o "$libs/${f##*/}" "$f"; done

code=$(git -C "$here" rev-list --count HEAD)
version=$(sed -n '/^\[package\]/,/^version/s/^version = "\([0-9]*\.[0-9]*\).*/\1/p' "$here/crates/oak-app/Cargo.toml").$code
cp -r "$here/android/res" "$out/"
cp "$here/assets/oak-icon.png" "$out/res/mipmap-xxxhdpi/logo.png"
"$tools/aapt2" compile --dir "$out/res" -o "$out/res.zip"
"$tools/aapt2" link -o "$out/base.apk" -I "$jar" --manifest "$here/android/AndroidManifest.xml" --java "$out/gen" \
    --version-code "$code" --version-name "$version" "$out/res.zip"
javac -nowarn -Xlint:-options -source 11 -target 11 -classpath "$jar" -d "$out/classes" \
    "$here"/android/java/io/github/thooton/oak/*.java "$out"/gen/io/github/thooton/oak/*.java
"$tools/d8$bat" --release --min-api 26 --lib "$jar" --output "$out/pack" "$out"/classes/io/github/thooton/oak/*.class
cp "$out/base.apk" "$out/unaligned.apk"
(cd "$out/pack" && jar uf ../unaligned.apk classes.dex lib)
"$tools/zipalign" -f -P 16 4 "$out/unaligned.apk" "$out/aligned.apk"

key=${OAK_KEYSTORE:-$HOME/.android/debug.keystore}
[ -n "$windows" ] && key=$(cygpath -m "$key")
[ -f "$key" ] || keytool -genkeypair -keystore "$key" -storepass android -keypass android -alias androiddebugkey \
    -dname "CN=Android Debug,O=Android,C=US" -keyalg RSA -keysize 2048 -validity 10000
OAK_KEY_PASS=${OAK_KEYSTORE_PASS:-android}
export OAK_KEY_PASS
"$tools/apksigner$bat" sign --ks "$key" --ks-pass env:OAK_KEY_PASS --out "$apk" "$out/aligned.apk"
rm -rf "$out" "$apk.idsig"
echo "Built $apk ($version)"
[ -z "$install" ] || adb ${serial:+-s "$serial"} install -r "$apk"
