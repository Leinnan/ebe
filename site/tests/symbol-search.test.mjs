// The ranking of the search box's "Symbols" group: `npm test`.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { apiPathOf, packageOf, prepareSymbols, searchSymbols } from '../src/lib/symbol-search.ts';

const ROWS = [
  ['core', 'core', 'package', 'core', 0],
  ['Vec', 'core::Vec', 'struct', 'core/struct.Vec', 0],
  ['push', 'core::Vec::push', 'method', 'core/struct.Vec#method.push', 0],
  ['push_str', 'core::String::push_str', 'method', 'core/struct.String#method.push_str', 0],
  ['VecIntoIter', 'core::VecIntoIter', 'struct', 'core/struct.VecIntoIter', 0],
  ['Vector2', 'raylib::Vector2', 'struct', 'raylib/struct.Vector2', 0],
  ['vec2', 'gamekit::vec2', 'fn', 'gamekit#fn.vec2', 0],
  ['DrawText', 'raylib::DrawText', 'fn', 'raylib#fn.DrawText', 1],
  ['draw_text', 'raylib::draw_text', 'fn', 'raylib#fn.draw_text', 0],
  ['Window', 'sdl3::Window', 'struct', 'sdl3/struct.Window', 0],
  ['SDL_Window', 'sdl3::sys::SDL_Window', 'struct', 'sdl3/sys/struct.SDL_Window', 1],
  ['ws', 'core::http::ws', 'package', 'core/http/ws', 0],
  ['connect', 'core::http::ws::connect', 'fn', 'core/http/ws#fn.connect', 0],
  ['connect', 'core::net::TcpStream::connect', 'method', 'core/net/struct.TcpStream#method.connect', 0],
  ['Request', 'core::http::Request', 'struct', 'core/http/struct.Request', 0],
  ['header', 'core::http::Request::header', 'method', 'core/http/struct.Request#method.header', 0],
];

const symbols = prepareSymbols(ROWS);
const names = (query, options) => searchSymbols(symbols, query, options).map((row) => row[1]);

test('an exact name comes first, then names that start with the query', () => {
  assert.deepEqual(names('vec'), ['core::Vec', 'core::VecIntoIter', 'raylib::Vector2', 'gamekit::vec2', 'core::Vec::push']);
});

test('core comes before vendor among equal matches', () => {
  assert.deepEqual(names('connect'), ['core::http::ws::connect', 'core::net::TcpStream::connect']);
  assert.equal(names('vec')[0], 'core::Vec');
});

test('C bindings come after hand-written code that matches as well', () => {
  assert.deepEqual(names('window'), ['sdl3::Window', 'sdl3::sys::SDL_Window']);
});

test('an exact match of a binding still beats a weaker match', () => {
  assert.equal(names('DrawText')[0], 'raylib::DrawText');
});

test('a path matches the last segments of qualified names', () => {
  assert.deepEqual(names('Vec::push'), ['core::Vec::push']);
  assert.deepEqual(names('vec::pu'), ['core::Vec::push']);
  assert.deepEqual(names('http::ws'), ['core::http::ws', 'core::http::ws::connect']);
  assert.deepEqual(names('core::vec'), ['core::Vec', 'core::VecIntoIter', 'core::Vec::push']);
});

test('anything else in the path matches last', () => {
  assert.deepEqual(names('request::'), ['core::http::Request::header']);
  assert.deepEqual(names('quest'), ['core::http::Request', 'core::http::Request::header']);
});

test('a scope keeps one package', () => {
  assert.deepEqual(names('connect', { scope: 'core/net' }), ['core::net::TcpStream::connect']);
  assert.deepEqual(names('e', { scope: 'core/http' }).sort(), ['core::http::Request', 'core::http::Request::header']);
});

test('the limit and an empty query', () => {
  assert.equal(names('e', { limit: 3 }).length, 3);
  assert.deepEqual(names('   '), []);
});

test('ids become site paths and packages', () => {
  assert.equal(apiPathOf('core/struct.Vec#method.push'), '/api/core/struct.Vec/#method.push');
  assert.equal(apiPathOf('core#fn.min'), '/api/core/#fn.min');
  assert.equal(apiPathOf('core/http/ws'), '/api/core/http/ws/');
  assert.equal(packageOf('core/http/struct.Request#method.header'), 'core/http');
  assert.equal(packageOf('core#fn.min'), 'core');
  assert.equal(packageOf('core/http/ws'), 'core/http/ws');
  assert.equal(packageOf('core/prim.str'), 'core');
});
