// Potify Desktop — GPL-3.0-only.
// Port of Myspoti's JsonPaths.kt (https://github.com/kota-zo/myspoti), GPL-3.0.
//
// Lenient reads over Spotify's JSON: a missing or null field gives None, never a panic.

use serde_json::Value;

pub trait JsonPath {
    /// Walks a dotted path such as `"data.searchV2.tracksV2"`.
    fn at(&self, path: &str) -> Option<&Value>;

    fn str_at(&self, path: &str) -> Option<String> {
        self.at(path).and_then(Value::as_str).map(str::to_owned)
    }
    fn i64_at(&self, path: &str) -> Option<i64> {
        let v = self.at(path)?;
        v.as_i64()
            .or_else(|| v.as_f64().map(|f| f as i64))
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    }
    fn bool_at(&self, path: &str) -> Option<bool> {
        self.at(path).and_then(Value::as_bool)
    }
    fn list(&self, path: &str) -> &[Value] {
        self.at(path).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
    }
    fn typename(&self) -> Option<String> {
        self.str_at("__typename")
    }
}

impl JsonPath for Value {
    fn at(&self, path: &str) -> Option<&Value> {
        let mut node = self;
        if path.is_empty() {
            return Some(node);
        }
        for key in path.split('.') {
            node = node.as_object()?.get(key)?;
            if node.is_null() {
                return None;
            }
        }
        Some(node)
    }
}

impl JsonPath for Option<&Value> {
    fn at(&self, path: &str) -> Option<&Value> {
        self.and_then(|v| v.at(path))
    }
}
