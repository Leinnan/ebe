/* The transcoder includes "zstd.h" from here. Basis Universal carries the header of
 * Zstandard 1.4.9; the library linked in is vendor/zstd's, 1.5.7, so this forwards to that
 * library's header, beside this package in vendor/ (in a checkout and in an install alike),
 * and the declarations match the code. */
#include "../../../../zstd/native/zstd/lib/zstd.h"
