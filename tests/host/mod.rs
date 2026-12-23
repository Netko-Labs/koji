//! What mirin's host does with what it is sent, and as strictly: a change to
//! something it does not have is refused, whatever it could have meant.

use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Plain(String),
    Text(String),
    List(Vec<Json>),
    Object(Vec<(String, Json)>),
}

pub fn read(text: &str) -> Json {
    let mut reader = Reader { text: text.as_bytes(), at: 0 };
    let value = reader.value();
    assert_eq!(reader.at, text.len(), "more after the end of {text}");
    value
}

struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn eat(&mut self, c: u8) -> bool {
        let is = self.text.get(self.at) == Some(&c);
        self.at += usize::from(is);
        is
    }

    fn need(&mut self, c: u8) {
        let near = String::from_utf8_lossy(&self.text[self.at.saturating_sub(40)..]);
        let near: String = near.chars().take(80).collect();
        assert!(self.eat(c), "no `{}` in …{near}", c as char);
    }

    fn blank(&mut self) {
        while self.eat(b' ') {}
    }

    fn value(&mut self) -> Json {
        self.blank();
        let value = self.solid();
        self.blank();
        value
    }

    fn solid(&mut self) -> Json {
        if self.eat(b'{') {
            self.blank();
            let mut fields = Vec::new();
            while !self.eat(b'}') {
                if !fields.is_empty() {
                    self.need(b',');
                    self.blank();
                }
                let name = self.text();
                self.blank();
                self.need(b':');
                assert!(fields.iter().all(|(n, _)| *n != name), "`{name}` twice");
                fields.push((name, self.value()));
            }
            return Json::Object(fields);
        }
        if self.eat(b'[') {
            let mut items = Vec::new();
            while !self.eat(b']') {
                if !items.is_empty() {
                    self.need(b',');
                }
                items.push(self.value());
            }
            return Json::List(items);
        }
        if self.text[self.at] == b'"' {
            return Json::Text(self.text());
        }
        let start = self.at;
        while !matches!(self.text.get(self.at), None | Some(b',' | b'}' | b']' | b' ')) {
            self.at += 1;
        }
        let plain = String::from_utf8_lossy(&self.text[start..self.at]).to_string();
        let known = matches!(plain.as_str(), "true" | "false");
        assert!(known || plain.parse::<f64>().is_ok_and(f64::is_finite), "`{plain}` is no value");
        Json::Plain(plain)
    }

    fn text(&mut self) -> String {
        self.need(b'"');
        let mut out = Vec::new();
        while !self.eat(b'"') {
            let c = self.text[self.at];
            assert!(c >= 32, "a control character in text");
            self.at += 1;
            if c != b'\\' {
                out.push(c);
                continue;
            }
            if let Some(c @ (b'"' | b'\\')) = self.text.get(self.at) {
                out.push(*c);
                self.at += 1;
                continue;
            }
            self.need(b'u');
            let hex = std::str::from_utf8(&self.text[self.at..self.at + 4]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            self.at += 4;
        }
        String::from_utf8(out).unwrap()
    }
}

impl Json {
    pub fn get(&self, name: &str) -> Option<&Json> {
        let Json::Object(fields) = self else { return None };
        fields.iter().find(|(n, _)| n == name).map(|(_, value)| value)
    }

    pub fn at(&self, name: &str) -> &str {
        match self.get(name) {
            Some(Json::Text(text)) => text,
            _ => panic!("no `{name}` in {self:?}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub props: Json,
    pub words: Vec<Json>,
    pub children: Vec<Node>,
}

impl Node {
    pub fn read(json: &Json) -> Node {
        let kind = json.at("type").to_string();
        let props = json.get("props").unwrap().clone();
        let inside = match json.get("children") {
            Some(Json::List(items)) => items.clone(),
            _ => Vec::new(),
        };
        let (children, words) = match kind.as_str() {
            "view" => (inside.iter().map(Node::read).collect(), Vec::new()),
            _ => (Vec::new(), inside),
        };
        Node { id: props.at("id").to_string(), kind, props, words, children }
    }

    /// The same tree whatever its ids are.
    pub fn shown(&self, depth: usize, out: &mut String) {
        let Json::Object(props) = &self.props else { panic!() };
        let mut props: Vec<_> = props.iter().filter(|(name, _)| name != "id").collect();
        props.sort_by_key(|(name, _)| name);
        let pad = "  ".repeat(depth);
        out.push_str(&format!("{pad}{} {props:?} {:?}\n", self.kind, self.words));
        self.children.iter().for_each(|child| child.shown(depth + 1, out));
    }

    fn find(&mut self, id: &str) -> Option<&mut Node> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|child| child.find(id))
    }

    fn take(&mut self, id: &str) -> Option<Node> {
        if let Some(at) = self.children.iter().position(|child| child.id == id) {
            return Some(self.children.remove(at));
        }
        self.children.iter_mut().find_map(|child| child.take(id))
    }

    fn ids(&self, seen: &mut HashSet<String>) {
        assert!(seen.insert(self.id.clone()), "two elements are {}", self.id);
        self.children.iter().for_each(|child| child.ids(seen));
    }

    fn put(&mut self, op: &Json, node: Node) {
        let parent = self.find(op.at("parent")).expect("nothing to put it in");
        assert_eq!(parent.kind, "view");
        let at = match op.get("before") {
            Some(Json::Text(id)) => {
                parent.children.iter().position(|c| c.id == *id).expect("nothing to put it before")
            }
            _ => parent.children.len(),
        };
        parent.children.insert(at, node);
    }

    /// Does what a line of changes says, and gives how many there were.
    pub fn patch(&mut self, line: &Json) -> usize {
        let Some(Json::List(ops)) = line.get("patch") else { panic!("not a patch: {line:?}") };
        assert!(!ops.is_empty(), "a patch of nothing");
        for op in ops {
            match op.at("op") {
                "insert" => self.put(op, Node::read(op.get("node").unwrap())),
                "move" => {
                    let node = self.take(op.at("id")).expect("nothing to move");
                    self.put(op, node);
                }
                "remove" => drop(self.take(op.at("id")).expect("nothing to remove")),
                "set" => {
                    let new = Node::read(op.get("node").unwrap());
                    let old = self.find(op.at("id")).expect("nothing to set");
                    assert_eq!((&old.id, &old.kind), (&new.id, &new.kind));
                    assert!(new.children.is_empty());
                    (old.props, old.words) = (new.props, new.words);
                }
                other => panic!("no `{other}`"),
            }
        }
        self.ids(&mut HashSet::new());
        ops.len()
    }
}
