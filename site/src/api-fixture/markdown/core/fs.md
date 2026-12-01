# core::fs

Package `core::fs` of the core library. Import it with `use core::fs;`.

Files and directories: read and write them, list and walk directories. Paths are in `core::path`.

## Functions

### `is_hidden`

```ebe
pub fn is_hidden(name: str) -> bool
```

Whether a file of this name is hidden from listings.

Declared in `core/fs/fs.ebe` line 600. Only where `family = "unix"`.

### `read_to_string`

```ebe
pub fn read_to_string<P: AsPath>(path: P) -> Result<String, Error>
```

Everything in a file, as UTF-8 text.

Declared in `core/fs/fs.ebe` line 519.
