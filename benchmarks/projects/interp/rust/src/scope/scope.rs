use std::collections::HashMap;
use crate::value::Value;

/// The variables of one function call: a stack of blocks, innermost last.
pub struct Scope {
    frames: Vec<HashMap<String, Value>>,
}

impl Scope {
    pub fn new() -> Scope {
        let mut frames: Vec<HashMap<String, Value>> = Vec::new();
        frames.push(HashMap::new());
        Scope { frames: frames }
    }

    pub fn enter(&mut self) {
        self.frames.push(HashMap::new());
    }

    pub fn leave(&mut self) {
        self.frames.pop();
    }

    /// Create a variable in the innermost block.
    pub fn define(&mut self, name: &String, value: Value) {
        let top = self.frames.len() - 1;
        self.frames[top].insert(name.clone(), value);
    }

    pub fn has(&self, name: &String) -> bool {
        for i in 0..self.frames.len() {
            if self.frames[i].contains_key(name) {
                return true;
            }
        }
        false
    }

    /// Change the nearest variable of that name. False when there is none.
    pub fn assign(&mut self, name: &String, value: Value) -> bool {
        let mut i = self.frames.len();
        while i > 0 {
            i -= 1;
            if self.frames[i].contains_key(name) {
                self.frames[i].insert(name.clone(), value);
                return true;
            }
        }
        false
    }

    pub fn lookup(&self, name: &String) -> Option<Value> {
        let mut i = self.frames.len();
        while i > 0 {
            i -= 1;
            if let Some(value) = self.frames[i].get(name) {
                return Some(value.clone());
            }
        }
        None
    }
}
