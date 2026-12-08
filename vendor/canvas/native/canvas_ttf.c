// stb_truetype (v1.26, Sean Barrett, public domain / MIT; the copy raylib 6.2 ships) behind a
// few plain functions for the canvas package's fonts. STBTT_STATIC keeps its symbols to this
// file, so it links beside raylib's and Dear ImGui's own copies.
#include <stdlib.h>
#define STBTT_STATIC
#define STB_TRUETYPE_IMPLEMENTATION
#include "stb_truetype.h"

// A font read from `data` (kept by the caller while the font is used), or NULL.
void *ebe_canvas_ttf_open(const unsigned char *data, int length) {
    // stb_truetype trusts its input: refuse what does not start like a font file
    if (data == NULL || length < 12) return NULL;
    if (!stbtt__isfont((stbtt_uint8 *)data) && !(data[0] == 't' && data[1] == 't' && data[2] == 'c' && data[3] == 'f')) return NULL;
    stbtt_fontinfo *info = (stbtt_fontinfo *)calloc(1, sizeof(stbtt_fontinfo));
    if (info == NULL) return NULL;
    if (!stbtt_InitFont(info, data, stbtt_GetFontOffsetForIndex(data, 0))) {
        free(info);
        return NULL;
    }
    return info;
}

void ebe_canvas_ttf_close(void *font) {
    free(font);
}

// The scale that makes ascent - descent `pixels` tall (raylib's font size).
float ebe_canvas_ttf_scale(void *font, float pixels) {
    return stbtt_ScaleForPixelHeight((stbtt_fontinfo *)font, pixels);
}

void ebe_canvas_ttf_vmetrics(void *font, int *ascent, int *descent, int *line_gap) {
    stbtt_GetFontVMetrics((stbtt_fontinfo *)font, ascent, descent, line_gap);
}

int ebe_canvas_ttf_glyph_index(void *font, int codepoint) {
    return stbtt_FindGlyphIndex((stbtt_fontinfo *)font, codepoint);
}

// The unscaled advance of `codepoint`.
int ebe_canvas_ttf_advance(void *font, int codepoint) {
    int advance = 0;
    stbtt_GetCodepointHMetrics((stbtt_fontinfo *)font, codepoint, &advance, NULL);
    return advance;
}

// `codepoint` rendered at `scale` as one byte of coverage a pixel (free it with
// ebe_canvas_ttf_free), its size and its offset from the pen; NULL for an empty glyph.
unsigned char *ebe_canvas_ttf_bitmap(void *font, float scale, int codepoint, int *width, int *height, int *xoff, int *yoff) {
    *width = 0;
    *height = 0;
    *xoff = 0;
    *yoff = 0;
    return stbtt_GetCodepointBitmap((stbtt_fontinfo *)font, scale, scale, codepoint, width, height, xoff, yoff);
}

void ebe_canvas_ttf_free(unsigned char *bitmap) {
    stbtt_FreeBitmap(bitmap, NULL);
}
