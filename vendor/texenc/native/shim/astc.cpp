// Arm's astcenc behind a small C API: ASTC blocks of 4 by 4 from RGBA texels and back.
//
// A context holds the tables of one profile and quality, and making one costs more than a
// small level does, so the last one made is kept for the next call. One call runs at a
// time; a call splits its level over threads itself.

#include "astcenc.h"

#include <cstdint>
#include <cstring>
#include <mutex>
#include <thread>
#include <vector>

namespace {

std::mutex gate;
astcenc_context* kept = nullptr;
astcenc_profile kept_profile = ASTCENC_PRF_LDR;
float kept_quality = -1.0f;
unsigned int kept_threads = 0;
bool kept_decodes = false;

// the context for `profile` at `quality` over `threads` threads (held under `gate`)
astcenc_error context_for(astcenc_profile profile, float quality, unsigned int threads, bool decodes, astcenc_context** out) {
    if (kept && kept_profile == profile && kept_quality == quality && kept_threads == threads && kept_decodes == decodes) {
        *out = kept;
        return ASTCENC_SUCCESS;
    }
    if (kept) {
        astcenc_context_free(kept);
        kept = nullptr;
    }
    astcenc_config config;
    unsigned int flags = decodes ? ASTCENC_FLG_DECOMPRESS_ONLY : 0;
    astcenc_error status = astcenc_config_init(profile, 4, 4, 1, quality, flags, &config);
    if (status != ASTCENC_SUCCESS) {
        return status;
    }
    status = astcenc_context_alloc(&config, threads, &kept, nullptr);
    if (status != ASTCENC_SUCCESS) {
        kept = nullptr;
        return status;
    }
    kept_profile = profile;
    kept_quality = quality;
    kept_threads = threads;
    kept_decodes = decodes;
    *out = kept;
    return ASTCENC_SUCCESS;
}

// how many threads a level of `blocks` blocks is worth, of the `asked` (0 for every core)
unsigned int threads_for(size_t blocks, unsigned int asked) {
    unsigned int most = asked ? asked : std::thread::hardware_concurrency();
    if (most == 0) {
        most = 1;
    }
    // a thread for every 256 blocks at least: small levels are not worth the hand-over
    size_t worth = blocks / 256 + 1;
    return worth < most ? (unsigned int)worth : most;
}

const astcenc_swizzle RGBA = {ASTCENC_SWZ_R, ASTCENC_SWZ_G, ASTCENC_SWZ_B, ASTCENC_SWZ_A};

} // namespace

// Encodes the picture `rgba` (4 bytes a texel, rows from the top), `width` by `height`, as
// ASTC blocks of 4 by 4, 16 bytes each, into `out`, which holds `out_len` bytes: a block
// for every 4 by 4 texels, the sides rounded up. `srgb` says the colours are sRGB;
// `quality` is astcenc's, 0 (fastest) to 100 (exhaustive); `threads` is how many threads
// may work on it, 0 for one a core. 0, or astcenc's error.
extern "C" int ebe_astc_encode(uint8_t* out, size_t out_len, const uint8_t* rgba, uint32_t width, uint32_t height, int srgb, float quality, uint32_t threads) {
    std::lock_guard<std::mutex> hold(gate);
    size_t blocks = (size_t)((width + 3) / 4) * ((height + 3) / 4);
    unsigned int count = threads_for(blocks, threads);
    astcenc_context* context = nullptr;
    astcenc_error status = context_for(srgb ? ASTCENC_PRF_LDR_SRGB : ASTCENC_PRF_LDR, quality, count, false, &context);
    if (status != ASTCENC_SUCCESS) {
        return (int)status;
    }
    void* slice = const_cast<uint8_t*>(rgba);
    astcenc_image image;
    image.dim_x = width;
    image.dim_y = height;
    image.dim_z = 1;
    image.data_type = ASTCENC_TYPE_U8;
    image.data = &slice;
    if (count == 1) {
        status = astcenc_compress_image(context, &image, &RGBA, out, out_len, 0);
    } else {
        std::vector<astcenc_error> results(count, ASTCENC_SUCCESS);
        std::vector<std::thread> workers;
        workers.reserve(count - 1);
        for (unsigned int i = 1; i < count; ++i) {
            workers.emplace_back([&, i] { results[i] = astcenc_compress_image(context, &image, &RGBA, out, out_len, i); });
        }
        results[0] = astcenc_compress_image(context, &image, &RGBA, out, out_len, 0);
        for (std::thread& worker : workers) {
            worker.join();
        }
        for (astcenc_error result : results) {
            if (result != ASTCENC_SUCCESS) {
                status = result;
            }
        }
    }
    astcenc_compress_reset(context);
    return (int)status;
}

// Decodes the ASTC blocks of 4 by 4 in `blocks` (`len` bytes) into the picture `out`,
// `width` by `height`, 4 bytes a texel; with `srgb` the colours stay sRGB as stored. 0, or
// astcenc's error.
extern "C" int ebe_astc_decode(uint8_t* out, const uint8_t* blocks, size_t len, uint32_t width, uint32_t height, int srgb) {
    std::lock_guard<std::mutex> hold(gate);
    astcenc_context* context = nullptr;
    astcenc_error status = context_for(srgb ? ASTCENC_PRF_LDR_SRGB : ASTCENC_PRF_LDR, 60.0f, 1, true, &context);
    if (status != ASTCENC_SUCCESS) {
        return (int)status;
    }
    void* slice = out;
    astcenc_image image;
    image.dim_x = width;
    image.dim_y = height;
    image.dim_z = 1;
    image.data_type = ASTCENC_TYPE_U8;
    image.data = &slice;
    status = astcenc_decompress_image(context, blocks, len, &image, &RGBA, 0);
    astcenc_decompress_reset(context);
    return (int)status;
}

// What astcenc calls the error `status`.
extern "C" const char* ebe_astc_error(int status) {
    return astcenc_get_error_string((astcenc_error)status);
}
