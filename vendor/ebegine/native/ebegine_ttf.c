// stb_truetype (v1.26, Sean Barrett, public domain / MIT) behind a few plain functions for
// ebegine::text. STBTT_STATIC keeps its symbols to this file, so it links beside the copies
// of raylib, canvas and Dear ImGui.
#include <stdlib.h>
#define STBTT_STATIC
#define STB_TRUETYPE_IMPLEMENTATION
#include "stb_truetype.h"

// A font read from `data` (kept by the caller while the font is used), or NULL.
void *ebegine_ttf_open(const unsigned char *data, int length) {
    // stb_truetype trusts its input: refuse what does not start like a font file
    if (data == NULL || length < 12) return NULL;
    if (!stbtt__isfont((stbtt_uint8 *)data) && !(data[0] == 't' && data[1] == 't' && data[2] == 'c' && data[3] == 'f')) return NULL;
    int offset = stbtt_GetFontOffsetForIndex(data, 0);
    if (offset < 0 || offset >= length) return NULL;
    stbtt_fontinfo *info = (stbtt_fontinfo *)calloc(1, sizeof(stbtt_fontinfo));
    if (info == NULL) return NULL;
    if (!stbtt_InitFont(info, data, offset)) {
        free(info);
        return NULL;
    }
    return info;
}

void ebegine_ttf_close(void *font) {
    free(font);
}

// The scale that makes ascent - descent `pixels` tall.
float ebegine_ttf_scale(void *font, float pixels) {
    return stbtt_ScaleForPixelHeight((stbtt_fontinfo *)font, pixels);
}

void ebegine_ttf_vmetrics(void *font, int *ascent, int *descent, int *line_gap) {
    stbtt_GetFontVMetrics((stbtt_fontinfo *)font, ascent, descent, line_gap);
}

// 0 when the font has no glyph for `codepoint`.
int ebegine_ttf_glyph_index(void *font, int codepoint) {
    return stbtt_FindGlyphIndex((stbtt_fontinfo *)font, codepoint);
}

// The unscaled advance of `codepoint`.
int ebegine_ttf_advance(void *font, int codepoint) {
    int advance = 0;
    stbtt_GetCodepointHMetrics((stbtt_fontinfo *)font, codepoint, &advance, NULL);
    return advance;
}

// The box of `codepoint`'s pixels at `scale`, from the pen on the baseline, y down.
void ebegine_ttf_box(void *font, float scale, int codepoint, int *x0, int *y0, int *x1, int *y1) {
    *x0 = *y0 = *x1 = *y1 = 0;
    stbtt_GetCodepointBitmapBox((stbtt_fontinfo *)font, codepoint, scale, scale, x0, y0, x1, y1);
}

// `codepoint` drawn at `scale` into `out`, `width` by `height` bytes of coverage (the size
// of its box).
void ebegine_ttf_render(void *font, float scale, int codepoint, unsigned char *out, int width, int height) {
    stbtt_MakeCodepointBitmap((stbtt_fontinfo *)font, out, width, height, width, scale, scale, codepoint);
}

// How much closer (negative) or further `second` stands after `first`, unscaled: from the
// font's GPOS pair adjustments, or its kern table when it has no GPOS.
int ebegine_ttf_kern(void *font, int first, int second) {
    return stbtt_GetCodepointKernAdvance((stbtt_fontinfo *)font, first, second);
}

// `codepoint` at `scale` as a signed distance field into `out` (`capacity` bytes): `onedge`
// on the outline, `per_pixel` more for each pixel inside it, `padding` pixels around it.
// Gives its size and where its corner is from the pen on the baseline; 0 when it has no
// pixels or does not fit.
int ebegine_ttf_sdf(void *font, float scale, int codepoint, int padding, int onedge, float per_pixel, unsigned char *out, int capacity, int *width, int *height, int *xoff, int *yoff) {
    *width = *height = *xoff = *yoff = 0;
    int w = 0, h = 0, x = 0, y = 0;
    unsigned char *field = stbtt_GetCodepointSDF((stbtt_fontinfo *)font, scale, codepoint, padding, (unsigned char)onedge, per_pixel, &w, &h, &x, &y);
    if (field == NULL) return 0;
    if (w * h > capacity) {
        stbtt_FreeSDF(field, NULL);
        return 0;
    }
    for (int i = 0; i < w * h; i++) out[i] = field[i];
    stbtt_FreeSDF(field, NULL);
    *width = w;
    *height = h;
    *xoff = x;
    *yoff = y;
    return 1;
}
