//! The change notices a board write returns. The host emits each one after the write's commit, so a
//! write and its notice cannot be paired by hand (the core has no Tauri dependency).

/// One thing a write changed: the project, the entity kind and, when one row is meant, its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub project_id: Option<String>,
    pub entity: &'static str,
    pub id: Option<String>,
}

impl Notice {
    pub fn new(project_id: &str, entity: &'static str, id: &str) -> Self {
        Self {
            project_id: Some(project_id.to_string()),
            entity,
            id: Some(id.to_string()),
        }
    }

    /// A notice whose project or id may be absent: no project broadcasts, no id means the entity kind.
    pub fn scoped(project_id: Option<&str>, entity: &'static str, id: Option<&str>) -> Self {
        Self {
            project_id: project_id.map(str::to_string),
            entity,
            id: id.map(str::to_string),
        }
    }
}

/// The notices one write caused, in the order the host emits them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Notices(Vec<Notice>);

impl Notices {
    pub fn one(notice: Notice) -> Self {
        Self(vec![notice])
    }

    pub fn push(&mut self, notice: Notice) {
        self.0.push(notice);
    }

    pub fn extend(&mut self, other: Notices) {
        self.0.extend(other.0);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Notice> {
        self.0.iter()
    }
}

impl IntoIterator for Notices {
    type Item = Notice;
    type IntoIter = std::vec::IntoIter<Notice>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
