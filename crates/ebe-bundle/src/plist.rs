//! Property lists, as far as an app's `Info.plist` goes: made, read from the XML form, laid
//! one over another and written as XML.

/// A value of a property list. A dictionary keeps its keys sorted, as Xcode writes them.
#[derive(Debug, Clone, PartialEq)]
pub enum Plist {
    Dict(std::collections::BTreeMap<String, Plist>),
    Array(Vec<Plist>),
    String(String),
    Integer(i64),
    Bool(bool),
    /// An element this module does not look into (`real`, `date`, `data`), with its text.
    Other(String, String),
}

impl Plist {
    pub fn dict<const N: usize>(entries: [(&str, Plist); N]) -> Plist {
        Plist::Dict(entries.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
    }

    pub fn string(text: impl Into<String>) -> Plist {
        Plist::String(text.into())
    }

    pub fn strings<'a>(all: impl IntoIterator<Item = &'a str>) -> Plist {
        Plist::Array(all.into_iter().map(Plist::string).collect())
    }

    /// Lay `over` on this value: a dictionary takes the entries of the other, one inside
    /// another; any other value is replaced.
    pub fn merge(&mut self, over: Plist) {
        match (self, over) {
            (Plist::Dict(mine), Plist::Dict(theirs)) => {
                for (key, value) in theirs {
                    match mine.get_mut(&key) {
                        Some(old) => old.merge(value),
                        None => {
                            mine.insert(key, value);
                        }
                    }
                }
            }
            (mine, theirs) => *mine = theirs,
        }
    }

    /// The property list as an XML file.
    pub fn to_xml(&self) -> String {
        let mut out = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n",
        );
        self.write(&mut out, 0);
        out.push_str("</plist>\n");
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let tabs = "\t".repeat(depth);
        match self {
            Plist::Dict(entries) if entries.is_empty() => out.push_str(&format!("{tabs}<dict/>\n")),
            Plist::Dict(entries) => {
                out.push_str(&format!("{tabs}<dict>\n"));
                for (key, value) in entries {
                    out.push_str(&format!("{tabs}\t<key>{}</key>\n", escape(key)));
                    value.write(out, depth + 1);
                }
                out.push_str(&format!("{tabs}</dict>\n"));
            }
            Plist::Array(items) if items.is_empty() => out.push_str(&format!("{tabs}<array/>\n")),
            Plist::Array(items) => {
                out.push_str(&format!("{tabs}<array>\n"));
                for item in items {
                    item.write(out, depth + 1);
                }
                out.push_str(&format!("{tabs}</array>\n"));
            }
            Plist::String(text) => {
                out.push_str(&format!("{tabs}<string>{}</string>\n", escape(text)))
            }
            Plist::Integer(number) => out.push_str(&format!("{tabs}<integer>{number}</integer>\n")),
            Plist::Bool(yes) => out.push_str(&format!("{tabs}<{yes}/>\n")),
            Plist::Other(tag, text) => {
                out.push_str(&format!("{tabs}<{tag}>{}</{tag}>\n", escape(text)))
            }
        }
    }

    /// Read the XML form of a property list.
    pub fn from_xml(text: &str) -> Result<Plist, String> {
        let mut reader = Reader { rest: text };
        match reader.tag()? {
            Tag::Open(name) if name == "plist" => {}
            Tag::Open(name) | Tag::Empty(name) | Tag::Close(name) => {
                return Err(format!("a property list starts with `<plist>`, not with `<{name}>`"));
            }
        }
        let value = match reader.tag()? {
            Tag::Close(_) => return Err("the property list is empty".to_string()),
            tag => reader.value(tag)?,
        };
        Ok(value)
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

enum Tag {
    Open(String),
    Close(String),
    Empty(String),
}

struct Reader<'a> {
    rest: &'a str,
}

impl Reader<'_> {
    /// The next element tag; what comes before it (space, a comment, the declarations) is
    /// passed over.
    fn tag(&mut self) -> Result<Tag, String> {
        'skipping: loop {
            let start = self.rest.find('<').ok_or("the property list ends early")?;
            self.rest = &self.rest[start..];
            for (open, close) in [("<!--", "-->"), ("<?", "?>"), ("<!", ">")] {
                if self.rest.starts_with(open) {
                    let end = self.rest.find(close).ok_or("the property list ends early")?;
                    self.rest = &self.rest[end + close.len()..];
                    continue 'skipping;
                }
            }
            break;
        }
        let end = self.rest.find('>').ok_or("the property list ends early")?;
        let inner = &self.rest[1..end];
        self.rest = &self.rest[end + 1..];
        let name = |text: &str| text.split_whitespace().next().unwrap_or_default().to_string();
        Ok(if let Some(closed) = inner.strip_prefix('/') {
            Tag::Close(name(closed))
        } else if let Some(empty) = inner.strip_suffix('/') {
            Tag::Empty(name(empty))
        } else {
            Tag::Open(name(inner))
        })
    }

    /// The text up to the closing tag of `name`, which is passed.
    fn text(&mut self, name: &str) -> Result<String, String> {
        let close = format!("</{name}>");
        let end = self.rest.find(&close).ok_or_else(|| format!("`<{name}>` is not closed"))?;
        let text = unescape(&self.rest[..end]);
        self.rest = &self.rest[end + close.len()..];
        Ok(text)
    }

    /// The value that starts with `tag`.
    fn value(&mut self, tag: Tag) -> Result<Plist, String> {
        match tag {
            Tag::Close(name) => Err(format!("`</{name}>` closes nothing")),
            Tag::Empty(name) => Ok(match name.as_str() {
                "true" => Plist::Bool(true),
                "false" => Plist::Bool(false),
                "dict" => Plist::Dict(Default::default()),
                "array" => Plist::Array(Vec::new()),
                "string" => Plist::String(String::new()),
                _ => return Err(format!("`<{name}/>` is not a value of a property list")),
            }),
            Tag::Open(name) => match name.as_str() {
                "dict" => {
                    let mut entries = std::collections::BTreeMap::new();
                    loop {
                        match self.tag()? {
                            Tag::Close(_) => return Ok(Plist::Dict(entries)),
                            Tag::Open(key) if key == "key" => {
                                let key = self.text("key")?;
                                let tag = self.tag()?;
                                entries.insert(key, self.value(tag)?);
                            }
                            Tag::Open(other) | Tag::Empty(other) => {
                                return Err(format!(
                                    "`<{other}>` stands where a `<key>` is expected"
                                ));
                            }
                        }
                    }
                }
                "array" => {
                    let mut items = Vec::new();
                    loop {
                        match self.tag()? {
                            Tag::Close(_) => return Ok(Plist::Array(items)),
                            tag => items.push(self.value(tag)?),
                        }
                    }
                }
                "string" => Ok(Plist::String(self.text("string")?)),
                "integer" => {
                    let text = self.text("integer")?;
                    text.trim()
                        .parse()
                        .map(Plist::Integer)
                        .map_err(|_| format!("`{text}` is not a whole number"))
                }
                "real" | "date" | "data" => Ok(Plist::Other(name.clone(), self.text(&name)?)),
                _ => Err(format!("`<{name}>` is not a value of a property list")),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_property_list_reads_back_as_it_was_written() {
        let list = Plist::dict([
            ("CFBundleName", Plist::string("Rock & <Roll>")),
            ("UIDeviceFamily", Plist::Array(vec![Plist::Integer(1), Plist::Integer(2)])),
            ("UILaunchScreen", Plist::dict([])),
            ("LSRequiresIPhoneOS", Plist::Bool(true)),
            ("Scale", Plist::Other("real".into(), "1.5".into())),
            (
                "Scene",
                Plist::dict([(
                    "Roles",
                    Plist::Array(vec![Plist::dict([("Name", Plist::string("Default"))])]),
                )]),
            ),
        ]);
        let xml = list.to_xml();
        assert!(
            xml.contains("\t<key>CFBundleName</key>\n\t<string>Rock &amp; &lt;Roll&gt;</string>\n"),
            "{xml}"
        );
        assert!(xml.contains("\t<key>UILaunchScreen</key>\n\t<dict/>\n"), "{xml}");
        assert_eq!(Plist::from_xml(&xml).unwrap(), list);
    }

    #[test]
    fn a_list_laid_over_another_adds_and_replaces() {
        let mut list = Plist::dict([
            ("Name", Plist::string("a")),
            ("Ways", Plist::strings(["up", "down"])),
            ("Scene", Plist::dict([("Many", Plist::Bool(false)), ("Kept", Plist::Integer(1))])),
        ]);
        let over = "<?xml version=\"1.0\"?>\n<!-- mine -->\n<plist version=\"1.0\"><dict>\
                    <key>Ways</key><array><string>up</string></array>\
                    <key>Scene</key><dict><key>Many</key><true/></dict>\
                    <key>NSCameraUsageDescription</key><string>To scan</string></dict></plist>";
        list.merge(Plist::from_xml(over).unwrap());
        assert_eq!(
            list,
            Plist::dict([
                ("NSCameraUsageDescription", Plist::string("To scan")),
                ("Name", Plist::string("a")),
                ("Ways", Plist::strings(["up"])),
                ("Scene", Plist::dict([("Many", Plist::Bool(true)), ("Kept", Plist::Integer(1))])),
            ])
        );
    }

    #[test]
    fn what_is_not_a_property_list_is_said() {
        assert!(Plist::from_xml("{}").is_err());
        assert!(
            Plist::from_xml("<plist><dict><string>a</string></dict></plist>")
                .unwrap_err()
                .contains("`<key>`")
        );
        assert!(
            Plist::from_xml("<plist><dict><key>a</key><integer>x</integer></dict></plist>")
                .unwrap_err()
                .contains("whole number")
        );
    }
}
