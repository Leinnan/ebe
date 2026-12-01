// libui/darwin/undocumented.m logs a line every time a program starts, left over from
// debugging upstream. Compiling it through this file keeps the upstream file as it is and
// drops the line.
#import <Cocoa/Cocoa.h>
#define NSLog(...) ((void) 0)
#include "libui/darwin/undocumented.m"
