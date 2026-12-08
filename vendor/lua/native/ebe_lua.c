/*
** The C side of the Ebe Lua package: what Lua's API leaves to macros, the sandbox, and the
** one C function every Ebe function registered with Lua is called through.
**
** Lua reports an error by jumping (longjmp) to the nearest protected call. A jump across
** an Ebe frame would skip its drops, so no function here lets an error jump into Ebe:
**
** - an Ebe function is called by `dispatch`, which raises the error it returns only once
**   the Ebe frame has returned;
** - what can run a metamethod, and so raise anything (getting and setting a table's field,
**   calling a function), runs inside lua_pcall here and returns the status;
** - running out of memory outside a protected call ends the program (`at_panic`).
*/

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "lua.h"
#include "lauxlib.h"
#include "lualib.h"

/* How many instructions a script may still run, kept where the main thread's extra space
   points; coroutines are made with a copy of it, so they share it. */
typedef struct Budget {
  long long limit;
  long long left;
} Budget;
void ebe_lua_close(lua_State *L);

/* The Ebe function behind every registered function: `data` and `index` are the closure's
   upvalues. It returns how many results it pushed, or -1 with the error message on top. */
typedef int (*ebe_lua_callback)(void *data, lua_Integer index, lua_State *L);

static ebe_lua_callback dispatch_to = NULL;

static int dispatch(lua_State *L) {
  void *data = lua_touserdata(L, lua_upvalueindex(1));
  lua_Integer index = lua_tointeger(L, lua_upvalueindex(2));
  int results = dispatch_to(data, index, L);
  if (results < 0) {
    /* where the script called, as luaL_error says it */
    luaL_where(L, 1);
    lua_insert(L, -2);
    lua_concat(L, 2);
    return lua_error(L);
  }
  return results;
}

void ebe_lua_set_dispatch(ebe_lua_callback callback) {
  dispatch_to = callback;
}

/* Push a function that calls the dispatcher with `data` and `index`. */
void ebe_lua_push_function(lua_State *L, void *data, lua_Integer index) {
  lua_pushlightuserdata(L, data);
  lua_pushinteger(L, index);
  lua_pushcclosure(L, dispatch, 2);
}

static int at_panic(lua_State *L) {
  const char *message = lua_tostring(L, -1);
  fprintf(stderr, "lua: unprotected error: %s\n", message ? message : "(not a string)");
  fflush(stderr);
  abort();
  return 0;
}

/* `load` that takes text only: precompiled chunks can break the interpreter. */
static int text_load(lua_State *L) {
  int n = lua_gettop(L);
  luaL_checkany(L, 1);
  if (n < 3) {
    lua_settop(L, 3);
  } else if (n > 4) {
    lua_settop(L, 4);
  }
  lua_pushliteral(L, "t");
  lua_replace(L, 3);
  lua_pushvalue(L, lua_upvalueindex(1));
  lua_insert(L, 1);
  lua_call(L, lua_gettop(L) - 1, LUA_MULTRET);
  return lua_gettop(L);
}

static int open_sandbox(lua_State *L) {
  static const luaL_Reg libs[] = {
    {LUA_GNAME, luaopen_base},
    {LUA_COLIBNAME, luaopen_coroutine},
    {LUA_TABLIBNAME, luaopen_table},
    {LUA_STRLIBNAME, luaopen_string},
    {LUA_MATHLIBNAME, luaopen_math},
    {LUA_UTF8LIBNAME, luaopen_utf8},
    {NULL, NULL}
  };
  const luaL_Reg *lib;
  lua_Integer seed = (lua_Integer)lua_tointeger(L, 1);
  for (lib = libs; lib->func; lib++) {
    luaL_requiref(L, lib->name, lib->func, 1);
    lua_pop(L, 1);
  }
  lua_pushnil(L);
  lua_setglobal(L, "dofile");
  lua_pushnil(L);
  lua_setglobal(L, "loadfile");
  lua_getglobal(L, "load");
  lua_pushcclosure(L, text_load, 1);
  lua_setglobal(L, "load");
  /* math.randomseed(seed): the same numbers on every run */
  lua_getglobal(L, LUA_MATHLIBNAME);
  lua_getfield(L, -1, "randomseed");
  lua_pushinteger(L, seed);
  lua_call(L, 1, 0);
  lua_pop(L, 1);
  return 0;
}

/* A new state with the sandboxed libraries, math.random seeded with `seed`; NULL when there
   is no memory for one. */
lua_State *ebe_lua_new(lua_Integer seed) {
  lua_State *L = luaL_newstate();
  Budget *budget;
  if (L == NULL) {
    return NULL;
  }
  lua_atpanic(L, at_panic);
  budget = (Budget *)calloc(1, sizeof(Budget));
  if (budget == NULL) {
    lua_close(L);
    return NULL;
  }
  *(Budget **)lua_getextraspace(L) = budget;
  lua_pushcfunction(L, open_sandbox);
  lua_pushinteger(L, seed);
  if (lua_pcall(L, 1, 0, 0) != LUA_OK) {
    ebe_lua_close(L);
    return NULL;
  }
  return L;
}

/* The message handler of protected calls: the message with a traceback after it. */
static int traceback(lua_State *L) {
  const char *message = lua_tostring(L, 1);
  if (message == NULL) {
    if (luaL_callmeta(L, 1, "__tostring") && lua_type(L, -1) == LUA_TSTRING) {
      return 1;
    }
    message = lua_pushfstring(L, "(error object is a %s value)", luaL_typename(L, 1));
  }
  luaL_traceback(L, L, message, 1);
  return 1;
}

/* Call the function below `args` arguments on top, as lua_pcall does, with a traceback in
   the message of an error. */
int ebe_lua_pcall(lua_State *L, int args, int results) {
  int base = lua_gettop(L) - args;
  int status;
  lua_pushcfunction(L, traceback);
  lua_insert(L, base);
  status = lua_pcall(L, args, results, base);
  lua_remove(L, base);
  return status;
}

/* Load a chunk of text without running it: the function on top, or the message. */
int ebe_lua_load(lua_State *L, const char *code, size_t size, const char *name) {
  return luaL_loadbufferx(L, code, size, name, "t");
}

static int get_field(lua_State *L) {
  lua_gettable(L, 1);
  return 1;
}

static int set_field(lua_State *L) {
  lua_settable(L, 1);
  return 0;
}

/* t[k] with the key on top, metamethods and all: the key is replaced by the value, or by
   the message of an error. */
int ebe_lua_get(lua_State *L, int table) {
  table = lua_absindex(L, table);
  lua_pushcfunction(L, get_field);
  lua_pushvalue(L, table);
  lua_rotate(L, -3, 2);
  return lua_pcall(L, 2, 1, 0);
}

/* t[k] = v with the key and the value on top: both are popped, and the message of an error
   left in their place. */
int ebe_lua_set(lua_State *L, int table) {
  table = lua_absindex(L, table);
  lua_pushcfunction(L, set_field);
  lua_pushvalue(L, table);
  lua_rotate(L, -4, 2);
  return lua_pcall(L, 3, 0, 0);
}

#define BUDGET_STEP 1000

static Budget *budget_of(lua_State *L) {
  return *(Budget **)lua_getextraspace(L);
}

static void count_hook(lua_State *L, lua_Debug *ar) {
  Budget *budget = budget_of(L);
  (void)ar;
  if (budget == NULL || budget->limit <= 0) {
    return;
  }
  budget->left -= BUDGET_STEP;
  if (budget->left <= 0) {
    budget->left = budget->limit;
    luaL_error(L, "the script ran for more than %d instructions", (int)budget->limit);
  }
}

/* Stop a script with an error once it has run about `count` instructions since the last
   `ebe_lua_refill` (0 for no limit). */
void ebe_lua_set_limit(lua_State *L, long long count) {
  Budget *budget = budget_of(L);
  budget->limit = count;
  budget->left = count;
  if (count > 0) {
    lua_sethook(L, count_hook, LUA_MASKCOUNT, BUDGET_STEP);
  } else {
    lua_sethook(L, NULL, 0, 0);
  }
}

/* Give the script its whole budget again. */
void ebe_lua_refill(lua_State *L) {
  Budget *budget = budget_of(L);
  budget->left = budget->limit;
}

void ebe_lua_close(lua_State *L) {
  Budget *budget = budget_of(L);
  lua_close(L);
  free(budget);
}

/* What the macros of lua.h do. */
void ebe_lua_pop(lua_State *L, int n) {
  lua_pop(L, n);
}

lua_Integer ebe_lua_registry_get(lua_State *L, int ref) {
  return lua_rawgeti(L, LUA_REGISTRYINDEX, ref);
}

int ebe_lua_ref(lua_State *L) {
  return luaL_ref(L, LUA_REGISTRYINDEX);
}

void ebe_lua_unref(lua_State *L, int ref) {
  luaL_unref(L, LUA_REGISTRYINDEX, ref);
}

void ebe_lua_push_globals(lua_State *L) {
  lua_pushglobaltable(L);
}

lua_Integer ebe_lua_to_integer(lua_State *L, int index, int *is_integer) {
  return lua_tointegerx(L, index, is_integer);
}

lua_Number ebe_lua_to_number(lua_State *L, int index) {
  return lua_tonumberx(L, index, NULL);
}

/* The bytes of the string at `index` (never a number converted in place), NULL for any
   other value. */
const char *ebe_lua_string(lua_State *L, int index, size_t *len) {
  if (lua_type(L, index) != LUA_TSTRING) {
    *len = 0;
    return NULL;
  }
  return lua_tolstring(L, index, len);
}

/* How much memory the state uses, in bytes. */
size_t ebe_lua_memory(lua_State *L) {
  return (size_t)lua_gc(L, LUA_GCCOUNT, 0) * 1024 + (size_t)lua_gc(L, LUA_GCCOUNTB, 0);
}

void ebe_lua_collect(lua_State *L) {
  lua_gc(L, LUA_GCCOLLECT, 0);
}
