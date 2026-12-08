// A small C API over basis_universal's KTX2 transcoder, for vendor/basisu's Ebe side.
// Every function is extern "C" and takes plain integers and pointers.

#include <stdint.h>
#include <string.h>
#include <new>
#include "basisu_transcoder.h"

namespace {
bool started = false;

struct Ktx2 {
    basist::ktx2_transcoder transcoder;
    uint8_t* bytes;
};
}

extern "C" {

// Readies the transcoder's tables; safe to call more than once.
void ebe_basisu_init(void) {
    if (!started) {
        basist::basisu_transcoder_init();
        started = true;
    }
}

// Opens a KTX2 file of Basis Universal (ETC1S or UASTC) data, copying its bytes; null when
// it is not one.
void* ebe_ktx2_open(const uint8_t* data, uint32_t size) {
    ebe_basisu_init();
    Ktx2* k = new (std::nothrow) Ktx2();
    if (!k) {
        return nullptr;
    }
    k->bytes = new (std::nothrow) uint8_t[size ? size : 1];
    if (!k->bytes) {
        delete k;
        return nullptr;
    }
    memcpy(k->bytes, data, size);
    if (!k->transcoder.init(k->bytes, size) || !k->transcoder.start_transcoding()) {
        delete[] k->bytes;
        delete k;
        return nullptr;
    }
    return k;
}

void ebe_ktx2_close(void* handle) {
    Ktx2* k = (Ktx2*)handle;
    if (k) {
        k->transcoder.clear();
        delete[] k->bytes;
        delete k;
    }
}

// Writes eight numbers: width, height, levels, layers (0 for one), faces, whether it has
// alpha, whether it is UASTC (else ETC1S), and whether its colours are sRGB.
void ebe_ktx2_info(void* handle, uint32_t* out) {
    Ktx2* k = (Ktx2*)handle;
    out[0] = k->transcoder.get_width();
    out[1] = k->transcoder.get_height();
    out[2] = k->transcoder.get_levels();
    out[3] = k->transcoder.get_layers();
    out[4] = k->transcoder.get_faces();
    out[5] = k->transcoder.get_has_alpha() ? 1 : 0;
    out[6] = k->transcoder.is_uastc() ? 1 : 0;
    out[7] = k->transcoder.get_dfd_transfer_func() == basist::KTX2_KHR_DF_TRANSFER_SRGB ? 1 : 0;
}

// Writes the size of a level in texels (width, height) and in 4x4 blocks (across, down);
// false when there is no such level, layer or face.
int ebe_ktx2_level(void* handle, uint32_t level, uint32_t layer, uint32_t face, uint32_t* out) {
    Ktx2* k = (Ktx2*)handle;
    basist::ktx2_image_level_info info;
    if (!k->transcoder.get_image_level_info(info, level, layer, face)) {
        return 0;
    }
    out[0] = info.m_orig_width;
    out[1] = info.m_orig_height;
    out[2] = info.m_num_blocks_x;
    out[3] = info.m_num_blocks_y;
    return 1;
}

// Transcodes a level of a layer and face into `out`, of `size` bytes, in the format
// `format` (basist::transcoder_texture_format): blocks for block formats, rows of texels
// for RGBA32. Whether it went well.
int ebe_ktx2_transcode(void* handle, uint32_t level, uint32_t layer, uint32_t face, uint32_t format, uint8_t* out, uint32_t size) {
    Ktx2* k = (Ktx2*)handle;
    basist::transcoder_texture_format fmt = (basist::transcoder_texture_format)format;
    uint32_t unit = basist::basis_get_bytes_per_block_or_pixel(fmt);
    if (unit == 0) {
        return 0;
    }
    return k->transcoder.transcode_image_level(level, layer, face, out, size / unit, fmt) ? 1 : 0;
}

}
