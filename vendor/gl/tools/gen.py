#!/usr/bin/env python3
"""Writes src/ffi.ebe (the GL functions as Ebe externs) and native/gl_windows.c (the same
functions for Windows, whose opengl32.dll exports only OpenGL 1.1: each is looked up with
wglGetProcAddress the first time it is called) from the one list below.

Run from the package directory: python3 tools/gen.py
"""

import re
from pathlib import Path

# The functions OpenGL 3.3 core and OpenGL ES 3.0 (WebGL 2) share, which the package uses.
# `1.1` marks those opengl32.dll exports itself.
FUNCTIONS = """
1.1 GLenum glGetError(void)
1.1 const GLubyte* glGetString(GLenum name)
const GLubyte* glGetStringi(GLenum name, GLuint index)
1.1 void glGetIntegerv(GLenum pname, GLint* data)
1.1 void glGetFloatv(GLenum pname, GLfloat* data)
1.1 void glEnable(GLenum cap)
1.1 void glDisable(GLenum cap)
1.1 GLboolean glIsEnabled(GLenum cap)
1.1 void glBlendFunc(GLenum sfactor, GLenum dfactor)
void glBlendFuncSeparate(GLenum srcRGB, GLenum dstRGB, GLenum srcAlpha, GLenum dstAlpha)
void glBlendEquation(GLenum mode)
void glBlendEquationSeparate(GLenum modeRGB, GLenum modeAlpha)
void glBlendColor(GLfloat red, GLfloat green, GLfloat blue, GLfloat alpha)
1.1 void glDepthFunc(GLenum func)
1.1 void glDepthMask(GLboolean flag)
1.1 void glColorMask(GLboolean red, GLboolean green, GLboolean blue, GLboolean alpha)
1.1 void glCullFace(GLenum mode)
1.1 void glFrontFace(GLenum mode)
1.1 void glViewport(GLint x, GLint y, GLsizei width, GLsizei height)
1.1 void glScissor(GLint x, GLint y, GLsizei width, GLsizei height)
1.1 void glClear(GLbitfield mask)
1.1 void glClearColor(GLfloat red, GLfloat green, GLfloat blue, GLfloat alpha)
void glClearBufferfv(GLenum buffer, GLint drawbuffer, const GLfloat* value)
1.1 void glPolygonOffset(GLfloat factor, GLfloat units)
1.1 void glPixelStorei(GLenum pname, GLint param)
1.1 void glReadPixels(GLint x, GLint y, GLsizei width, GLsizei height, GLenum format, GLenum type, void* pixels)
1.1 void glFinish(void)
1.1 void glFlush(void)
1.1 void glLineWidth(GLfloat width)
1.1 void glGenTextures(GLsizei n, GLuint* textures)
1.1 void glDeleteTextures(GLsizei n, const GLuint* textures)
1.1 void glBindTexture(GLenum target, GLuint texture)
void glActiveTexture(GLenum texture)
1.1 void glTexImage2D(GLenum target, GLint level, GLint internalformat, GLsizei width, GLsizei height, GLint border, GLenum format, GLenum type, const void* pixels)
1.1 void glTexSubImage2D(GLenum target, GLint level, GLint xoffset, GLint yoffset, GLsizei width, GLsizei height, GLenum format, GLenum type, const void* pixels)
void glTexImage3D(GLenum target, GLint level, GLint internalformat, GLsizei width, GLsizei height, GLsizei depth, GLint border, GLenum format, GLenum type, const void* pixels)
void glTexSubImage3D(GLenum target, GLint level, GLint xoffset, GLint yoffset, GLint zoffset, GLsizei width, GLsizei height, GLsizei depth, GLenum format, GLenum type, const void* pixels)
void glCompressedTexImage2D(GLenum target, GLint level, GLenum internalformat, GLsizei width, GLsizei height, GLint border, GLsizei imageSize, const void* data)
1.1 void glTexParameteri(GLenum target, GLenum pname, GLint param)
1.1 void glTexParameterf(GLenum target, GLenum pname, GLfloat param)
void glGenerateMipmap(GLenum target)
void glGenBuffers(GLsizei n, GLuint* buffers)
void glDeleteBuffers(GLsizei n, const GLuint* buffers)
void glBindBuffer(GLenum target, GLuint buffer)
void glBufferData(GLenum target, GLsizeiptr size, const void* data, GLenum usage)
void glBufferSubData(GLenum target, GLintptr offset, GLsizeiptr size, const void* data)
void glBindBufferBase(GLenum target, GLuint index, GLuint buffer)
void glBindBufferRange(GLenum target, GLuint index, GLuint buffer, GLintptr offset, GLsizeiptr size)
void glGenVertexArrays(GLsizei n, GLuint* arrays)
void glDeleteVertexArrays(GLsizei n, const GLuint* arrays)
void glBindVertexArray(GLuint array)
void glEnableVertexAttribArray(GLuint index)
void glDisableVertexAttribArray(GLuint index)
void glVertexAttribPointer(GLuint index, GLint size, GLenum type, GLboolean normalized, GLsizei stride, const void* pointer)
void glVertexAttribIPointer(GLuint index, GLint size, GLenum type, GLsizei stride, const void* pointer)
void glVertexAttribDivisor(GLuint index, GLuint divisor)
void glVertexAttrib4f(GLuint index, GLfloat x, GLfloat y, GLfloat z, GLfloat w)
1.1 void glDrawArrays(GLenum mode, GLint first, GLsizei count)
1.1 void glDrawElements(GLenum mode, GLsizei count, GLenum type, const void* indices)
void glDrawArraysInstanced(GLenum mode, GLint first, GLsizei count, GLsizei instancecount)
void glDrawElementsInstanced(GLenum mode, GLsizei count, GLenum type, const void* indices, GLsizei instancecount)
GLuint glCreateShader(GLenum type)
void glShaderSource(GLuint shader, GLsizei count, const GLchar* const* string, const GLint* length)
void glCompileShader(GLuint shader)
void glGetShaderiv(GLuint shader, GLenum pname, GLint* params)
void glGetShaderInfoLog(GLuint shader, GLsizei bufSize, GLsizei* length, GLchar* infoLog)
void glDeleteShader(GLuint shader)
GLuint glCreateProgram(void)
void glAttachShader(GLuint program, GLuint shader)
void glBindAttribLocation(GLuint program, GLuint index, const GLchar* name)
void glLinkProgram(GLuint program)
void glGetProgramiv(GLuint program, GLenum pname, GLint* params)
void glGetProgramInfoLog(GLuint program, GLsizei bufSize, GLsizei* length, GLchar* infoLog)
void glDeleteProgram(GLuint program)
void glUseProgram(GLuint program)
GLint glGetUniformLocation(GLuint program, const GLchar* name)
GLint glGetAttribLocation(GLuint program, const GLchar* name)
void glUniform1i(GLint location, GLint v0)
void glUniform1f(GLint location, GLfloat v0)
void glUniform2f(GLint location, GLfloat v0, GLfloat v1)
void glUniform3f(GLint location, GLfloat v0, GLfloat v1, GLfloat v2)
void glUniform4f(GLint location, GLfloat v0, GLfloat v1, GLfloat v2, GLfloat v3)
void glUniform1iv(GLint location, GLsizei count, const GLint* value)
void glUniform1fv(GLint location, GLsizei count, const GLfloat* value)
void glUniform2fv(GLint location, GLsizei count, const GLfloat* value)
void glUniform3fv(GLint location, GLsizei count, const GLfloat* value)
void glUniform4fv(GLint location, GLsizei count, const GLfloat* value)
void glUniformMatrix3fv(GLint location, GLsizei count, GLboolean transpose, const GLfloat* value)
void glUniformMatrix4fv(GLint location, GLsizei count, GLboolean transpose, const GLfloat* value)
GLuint glGetUniformBlockIndex(GLuint program, const GLchar* uniformBlockName)
void glUniformBlockBinding(GLuint program, GLuint uniformBlockIndex, GLuint uniformBlockBinding)
void glGenFramebuffers(GLsizei n, GLuint* framebuffers)
void glDeleteFramebuffers(GLsizei n, const GLuint* framebuffers)
void glBindFramebuffer(GLenum target, GLuint framebuffer)
void glFramebufferTexture2D(GLenum target, GLenum attachment, GLenum textarget, GLuint texture, GLint level)
void glFramebufferTextureLayer(GLenum target, GLenum attachment, GLuint texture, GLint level, GLint layer)
void glFramebufferRenderbuffer(GLenum target, GLenum attachment, GLenum renderbuffertarget, GLuint renderbuffer)
GLenum glCheckFramebufferStatus(GLenum target)
void glGenRenderbuffers(GLsizei n, GLuint* renderbuffers)
void glDeleteRenderbuffers(GLsizei n, const GLuint* renderbuffers)
void glBindRenderbuffer(GLenum target, GLuint renderbuffer)
void glRenderbufferStorage(GLenum target, GLenum internalformat, GLsizei width, GLsizei height)
void glRenderbufferStorageMultisample(GLenum target, GLsizei samples, GLenum internalformat, GLsizei width, GLsizei height)
void glBlitFramebuffer(GLint srcX0, GLint srcY0, GLint srcX1, GLint srcY1, GLint dstX0, GLint dstY0, GLint dstX1, GLint dstY1, GLbitfield mask, GLenum filter)
void glDrawBuffers(GLsizei n, const GLenum* bufs)
1.1 void glReadBuffer(GLenum src)
void glGenSamplers(GLsizei count, GLuint* samplers)
void glDeleteSamplers(GLsizei count, const GLuint* samplers)
void glBindSampler(GLuint unit, GLuint sampler)
void glSamplerParameteri(GLuint sampler, GLenum pname, GLint param)
void glSamplerParameterf(GLuint sampler, GLenum pname, GLfloat param)
void glGenQueries(GLsizei n, GLuint* ids)
void glDeleteQueries(GLsizei n, const GLuint* ids)
void glBeginQuery(GLenum target, GLuint id)
void glEndQuery(GLenum target)
void glGetQueryObjectuiv(GLuint id, GLenum pname, GLuint* params)
"""

TYPES = {
    "void": None,
    "GLenum": "u32",
    "GLbitfield": "u32",
    "GLuint": "u32",
    "GLint": "i32",
    "GLsizei": "i32",
    "GLfloat": "f32",
    "GLboolean": "u8",
    "GLsizeiptr": "isize",
    "GLintptr": "isize",
}

POINTERS = {
    "const GLubyte*": "*u8",
    "GLint*": "*i32",
    "const GLint*": "*i32",
    "GLuint*": "*u32",
    "const GLuint*": "*u32",
    "GLfloat*": "*f32",
    "const GLfloat*": "*f32",
    "GLsizei*": "*i32",
    "const GLenum*": "*u32",
    "void*": "*u8",
    "const void*": "*u8",
    "const GLchar*": "*u8",
    "GLchar*": "*u8",
    "const GLchar* const*": "**u8",
}


def ebe_type(c):
    c = c.strip()
    if c in POINTERS:
        return POINTERS[c]
    return TYPES[c]


def snake(name):
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name).lower()


def parse():
    out = []
    for line in FUNCTIONS.strip().splitlines():
        legacy = line.startswith("1.1 ")
        if legacy:
            line = line[4:]
        m = re.match(r"(.+?)\s*\b(gl\w+)\((.*)\)", line)
        ret, name, params = m.group(1).strip(), m.group(2), m.group(3).strip()
        args = []
        if params != "void":
            for p in params.split(","):
                p = p.strip()
                pm = re.match(r"(.*?)(\w+)$", p)
                args.append((pm.group(1).strip(), pm.group(2)))
        out.append((legacy, ret, name, args))
    return out


def write_ebe(funcs):
    lines = [
        "// Generated by tools/gen.py; do not edit: change the list there and run it again.",
        "//",
        "// The OpenGL functions this package uses, under their C names: what OpenGL 3.3 core and",
        "// OpenGL ES 3.0 (WebGL 2) share. Calls go in `unchecked`. GLenum, GLbitfield and GLuint",
        "// are `u32`, GLint and GLsizei `i32`, GLboolean `u8`, and a `char *` is a `*u8` ending in",
        "// a NUL.",
        "",
        'extern "C" {',
    ]
    for legacy, ret, name, args in funcs:
        params = []
        for t, n in args:
            n = snake(n)
            if n in ("type", "ref", "fn", "match", "in", "impl"):
                n = n + "_"
            params.append(f"{n}: {ebe_type(t)}")
        r = ebe_type(ret)
        tail = f" -> {r}" if r else ""
        lines.append(f"    pub fn {name}({', '.join(params)}){tail};")
    lines.append("}")
    Path("src/ffi.ebe").write_text("\n".join(lines) + "\n")


def write_windows(funcs):
    lines = [
        "// Generated by tools/gen.py; do not edit: change the list there and run it again.",
        "//",
        "// opengl32.dll exports only OpenGL 1.1. The newer functions the package declares are",
        "// defined here under their own names: each looks itself up with wglGetProcAddress the",
        "// first time it is called, in the GL context current then, and calls through.",
        "#ifdef _WIN32",
        "#include <windows.h>",
        "#include <stddef.h>",
        "",
        "typedef unsigned int GLenum;",
        "typedef unsigned int GLbitfield;",
        "typedef unsigned int GLuint;",
        "typedef int GLint;",
        "typedef int GLsizei;",
        "typedef float GLfloat;",
        "typedef unsigned char GLboolean;",
        "typedef unsigned char GLubyte;",
        "typedef char GLchar;",
        "typedef ptrdiff_t GLsizeiptr;",
        "typedef ptrdiff_t GLintptr;",
        "",
        "static void *gl_lookup(const char *name) {",
        "    void *p = (void *)wglGetProcAddress(name);",
        "    if (p == 0 || p == (void *)1 || p == (void *)2 || p == (void *)3 || p == (void *)-1) {",
        '        HMODULE gl = GetModuleHandleA("opengl32.dll");',
        "        p = gl ? (void *)GetProcAddress(gl, name) : 0;",
        "    }",
        "    return p;",
        "}",
        "",
    ]
    for legacy, ret, name, args in funcs:
        if legacy:
            continue
        params = ", ".join(f"{t} {n}" for t, n in args) or "void"
        names = ", ".join(n for _, n in args)
        types = ", ".join(t for t, _ in args) or "void"
        ptr = f"pfn_{name}"
        lines.append(f"typedef {ret} (APIENTRY *{ptr}_t)({types});")
        lines.append(f"static {ptr}_t {ptr};")
        lines.append(f"{ret} {name}({params}) {{")
        lines.append(f'    if (!{ptr}) {ptr} = ({ptr}_t)gl_lookup("{name}");')
        call = f"{ptr}({names})"
        lines.append(f"    {'return ' if ret != 'void' else ''}{call};")
        lines.append("}")
        lines.append("")
    lines.append("#endif")
    Path("native/gl_windows.c").write_text("\n".join(lines) + "\n")


funcs = parse()
write_ebe(funcs)
write_windows(funcs)
print(f"{len(funcs)} functions")
