#!/bin/bash
# Builds build/rusty-<version>.jar: the Rust engine plus the thin Java layer. No Gradle, 26.x has readable names.
set -euo pipefail
cd "$(dirname "$0")"
OC="$HOME/Library/Application Support/Polyfrost/OneClient"
JDK="$OC/metadata/java/microsoft-jdk-25.0.5.1-macos-aarch64/jdk-25.0.5.1+2/Contents/Home"
LIB="$OC/metadata/libraries"
VERSION=0.1.0
# The home folder has a name in it, and Rust writes file paths into the library. Swap it out.
export RUSTFLAGS="--remap-path-prefix=$HOME=/build"
(cd engine && cargo build --release 2>&1 | grep -E "^(warning: unused|error)|-->|Finished" || true)
[ -f engine/target/release/librusty.dylib ]
CP="$OC/metadata/versions/26.2-0.20.1/26.2-0.20.1.jar"
while IFS= read -r j; do CP="$CP:$j"; done < <(find "$LIB" -name '*.jar' ! -name '*natives*')
CP="$CP:$(ls "$OC/clusters/26.2 Fabric/mods/"sodium-fabric-*.jar | head -1):$(ls "$OC/clusters/26.2 Fabric/mods/"modmenu-*.jar | head -1):$(ls "$OC/clusters/26.2 Fabric/mods/"vitrail-*.jar | head -1)"
rm -rf build/classes && mkdir -p build/classes/natives
"$JDK/bin/javac" --release 25 -nowarn -proc:none -encoding UTF-8 -cp "$CP" -d build/classes $(find java/src/main -name '*.java') 2>&1 | grep -vE '^(Note|warning:)' || true
[ -f build/classes/dev/abel/rusty/RustyBackend.class ]
cp -R java/resources/. build/classes/
cp engine/target/release/librusty.dylib build/classes/natives/
mkdir -p build/classes/META-INF/licenses/rusty
cp LICENSE COPYING THIRD-PARTY.txt build/classes/META-INF/licenses/rusty/
"$JDK/bin/jar" --create --file "build/rusty-$VERSION.jar" -C build/classes .
echo "built build/rusty-$VERSION.jar ($(du -h "build/rusty-$VERSION.jar" | cut -f1))"

# The test-only bench mod.
rm -rf build/bench && mkdir -p build/bench
"$JDK/bin/javac" --release 25 -nowarn -proc:none -encoding UTF-8 -cp "$CP" -d build/bench $(find bench/src -name '*.java') 2>&1 | grep -vE '^(Note|warning:)' || true
[ -f build/bench/dev/abel/bench/Bench.class ]
cp bench/resources/* build/bench/
"$JDK/bin/jar" --create --file build/rusty-bench.jar -C build/bench .
