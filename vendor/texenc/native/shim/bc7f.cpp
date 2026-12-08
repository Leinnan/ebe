// The bc7f BC7 encoder and the BC7 decoder of Basis Universal 2.5's transcoder, behind a
// small C API.
//
// The transcoder is compiled here as one unit with its namespaces renamed, so a program
// can link it beside vendor/basisu's transcoder (Basis Universal 1.16), whose `basist` and
// `basisu` names would clash with these.

#define basist ebe_bc7f_basist
#define basisu ebe_bc7f_basisu
#define astc_helpers ebe_bc7f_astc_helpers
#include "basisu_transcoder.cpp"

#include <cstring>

// the transcoder's tables, made once by whichever thread first needs them (a function's
// static is made under a lock)
static void ready() {
    static bool made = (basist::basisu_transcoder_init(), true);
    (void)made;
}

// Encodes `count` blocks of 4 by 4 RGBA texels (64 bytes each, rows from the top) as BC7
// blocks of 16 bytes, with the bc7f::cPackBC7Flag* `flags`.
extern "C" void ebe_bc7f_encode(uint8_t* out, const uint8_t* texels, size_t count, uint32_t flags) {
    ready();
    for (size_t i = 0; i < count; ++i) {
        // bc7f reads texels through 32-bit pointers
        alignas(uint32_t) basist::color_rgba block[16];
        std::memcpy(block, texels + i * 64, sizeof(block));
        basist::bc7f::fast_pack_bc7_auto_rgba(out + i * 16, block, flags);
    }
}

// Decodes `count` BC7 blocks into 64 bytes of RGBA texels each; the number decoded, which is
// less than `count` when a block is not valid BC7 (that block is left black).
extern "C" size_t ebe_bc7f_decode(uint8_t* out, const uint8_t* blocks, size_t count) {
    ready();
    size_t good = 0;
    for (size_t i = 0; i < count; ++i) {
        alignas(uint32_t) basist::color_rgba block[16];
        if (basist::bc7u::unpack_bc7(blocks + i * 16, block)) {
            good++;
        } else {
            std::memset(block, 0, sizeof(block));
        }
        std::memcpy(out + i * 64, block, sizeof(block));
    }
    return good;
}
