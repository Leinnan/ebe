// GLFW's Cocoa backend has to be compiled as Objective-C. raylib's Makefile does that with
// `-x objective-c -U_GNU_SOURCE`; this file gets the same result from its extension.
#undef _GNU_SOURCE
#include "raylib/src/rglfw.c"
