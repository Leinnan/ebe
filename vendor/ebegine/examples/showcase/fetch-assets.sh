#!/bin/sh
# Fetches the scenes the showcase is tried on from the Khronos glTF sample assets, at a
# fixed commit, into assets/fetched (which git ignores): about 66 MB, once.
#
#   Sponza (glTF, 71 files, 52.7 MB)   CRYENGINE Limited License Agreement
#   SheenChair.glb (4.1 MB)            CC0 1.0
#   AnisotropyBarnLamp.glb (7.8 MB)    CC BY 4.0, Khronos Group
#   ClearCoatCarPaint.glb (0.1 MB)     CC0 1.0
#   TransmissionTest.glb (1.5 MB)      CC0 1.0
#
# Each model's own LICENSE.md is fetched beside it. They are kept out of the repository and
# fetched by each who runs the showcase on them:
#
#   sh vendor/ebegine/examples/showcase/fetch-assets.sh
#   ebe run -- --scene assets/fetched/Sponza/Sponza.gltf
set -eu
commit=e124e8d8d7330a5372bc2b4d00d39a4a9d7997ea
base="https://raw.githubusercontent.com/KhronosGroup/glTF-Sample-Assets/$commit/Models"
here=$(cd "$(dirname "$0")" && pwd)
out="$here/assets/fetched"
mkdir -p "$out"

fetch() {
    # fetch REMOTE LOCAL: once, and not again while the file is there
    if [ ! -s "$2" ]; then
        mkdir -p "$(dirname "$2")"
        curl -fsSL --retry 3 -o "$2.part" "$base/$1"
        mv "$2.part" "$2"
    fi
}

# Sponza: the .gltf, its .bin and every image it names
fetch Sponza/glTF/Sponza.gltf "$out/Sponza/Sponza.gltf"
fetch Sponza/LICENSE.md "$out/Sponza/LICENSE.md"
for uri in $(grep -o '"uri"[[:space:]]*:[[:space:]]*"[^"]*"' "$out/Sponza/Sponza.gltf" | sed 's/.*"\([^"]*\)"$/\1/'); do
    case "$uri" in
        */* | ..* | *[!A-Za-z0-9._-]*) echo "skipping an unexpected file name: $uri" >&2 ;;
        *) fetch "Sponza/glTF/$uri" "$out/Sponza/$uri" ;;
    esac
done

for model in SheenChair AnisotropyBarnLamp ClearCoatCarPaint TransmissionTest; do
    fetch "$model/glTF-Binary/$model.glb" "$out/$model/$model.glb"
    fetch "$model/LICENSE.md" "$out/$model/LICENSE.md"
done
echo "fetched into $out"
