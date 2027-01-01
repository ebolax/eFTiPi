//! Same-pane moves. A batch returns to the UI on a conflict, so the session
//! remains available while the user decides.
use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::SystemTime;

use eftipi_remote::{Error, ErrorKind, Session, path};

use crate::local;
use crate::pane::Side;
use crate::session::LogKind;
use crate::transfers::{Exists, numbered_path};

#[derive(Clone, PartialEq, Eq)]
pub struct Info {
    pub dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

pub struct Batch {
    pub dir: String,
    pub target: String,
    names: Vec<String>,
    answer: Option<(Info, Info, Exists)>,
    files: Option<Exists>,
    folders: Option<Exists>,
}

pub struct Pending {
    pub side: Side,
    pub from: String,
    pub to: String,
    pub source: Info,
    pub target: Info,
    pub choice: Exists,
    pub all: bool,
    batch: Batch,
}

impl Pending {
    pub fn decide(mut self) -> Batch {
        if self.all && self.source.dir == self.target.dir {
            if self.source.dir {
                self.batch.folders = Some(self.choice);
            } else {
                self.batch.files = Some(self.choice);
            }
        }
        self.batch.answer = Some((self.source, self.target, self.choice));
        self.batch
    }
}

/// Serialize local batches without blocking the UI on a large directory merge.
pub struct LocalWorker {
    pub tx: mpsc::Sender<Batch>,
    pub rx: mpsc::Receiver<Report>,
}

pub struct Report {
    pub dir: String,
    pub target: String,
    pub log: Vec<(LogKind, String)>,
    pub pending: Option<Pending>,
}

impl LocalWorker {
    pub fn start(ctx: egui::Context) -> Self {
        let (tx, requests) = mpsc::channel::<Batch>();
        let (reports, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for batch in requests {
                let dir = batch.dir.clone();
                let target = batch.target.clone();
                let mut log = Vec::new();
                let pending = match batch.run(Store::Local, |kind, text| log.push((kind, text))) {
                    Ok(pending) => pending,
                    Err(e) => {
                        log.push((LogKind::Error, e.message));
                        None
                    }
                };
                if reports
                    .send(Report {
                        dir,
                        target,
                        log,
                        pending,
                    })
                    .is_err()
                {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { tx, rx }
    }
}

pub enum Store<'a> {
    Local,
    Remote(&'a mut dyn Session),
}

impl Batch {
    pub fn new(dir: String, target: String, mut names: Vec<String>) -> Self {
        names.reverse();
        Self {
            dir,
            target,
            names,
            answer: None,
            files: None,
            folders: None,
        }
    }

    pub fn run(
        mut self,
        mut store: Store<'_>,
        mut log: impl FnMut(LogKind, String),
    ) -> Result<Option<Pending>, Error> {
        while let Some(name) = self.names.pop() {
            if matches!(name.as_str(), "" | "." | "..") || name.contains('/') {
                return Err(Error::new("Invalid move source name"));
            }
            let from = store.join(&self.dir, &name);
            let to = store.join(&self.target, &name);
            let answer = self.answer.take();
            if matches!(answer, Some((_, _, Exists::Skip))) {
                log(LogKind::Status, format!("Skipped {from}"));
                continue;
            }
            let result = (|| {
                let Some(target) = store.info(&to)? else {
                    return store.move_new(&from, &to).map(|_| None);
                };
                let source = store
                    .info(&from)?
                    .ok_or_else(|| Error::new("source no longer exists"))?;
                let choice = if let Some((old_source, old_target, choice)) = answer {
                    // Never use a stale confirmation for a changed file.
                    (source == old_source && target == old_target).then_some(choice)
                } else {
                    match (source.dir, target.dir) {
                        (true, true) => self.folders,
                        (false, false) => self.files,
                        _ => None,
                    }
                };
                let Some(choice) = choice else {
                    return Ok(Some((source, target)));
                };
                match choice {
                    Exists::Rename => store.move_numbered(&from, &to, source.dir)?,
                    Exists::Skip => log(LogKind::Status, format!("Skipped {from}")),
                    _ if source.dir != target.dir => {
                        return Err(Error::new("file and folder types differ"));
                    }
                    Exists::Overwrite if source.dir => {
                        store.merge(&from, &to, &mut log)?;
                    }
                    Exists::Ask | Exists::Resume => return Err(Error::new("invalid move action")),
                    _ => {
                        if let Some(reason) = choice.skip_reason(
                            (source.size, source.modified),
                            (target.size, target.modified),
                        ) {
                            log(LogKind::Status, format!("Skipped {from}: {reason}"));
                        } else {
                            store.replace(&from, &to)?;
                        }
                    }
                }
                Ok(None)
            })();
            match result {
                Ok(Some((source, target))) => {
                    self.names.push(name);
                    return Ok(Some(Pending {
                        side: match store {
                            Store::Local => Side::Local,
                            Store::Remote(_) => Side::Remote,
                        },
                        from,
                        to,
                        choice: if source.dir == target.dir {
                            Exists::Overwrite
                        } else {
                            Exists::Rename
                        },
                        source,
                        target,
                        all: false,
                        batch: self,
                    }));
                }
                Ok(None) => {}
                Err(e) if e.kind == ErrorKind::Disconnected => return Err(e),
                Err(e) => log(LogKind::Error, format!("Moving {from} to {to}: {e}")),
            }
        }
        Ok(None)
    }
}

fn io_error(e: std::io::Error) -> Error {
    Error::new(e.to_string())
}

impl Store<'_> {
    fn join(&self, dir: &str, name: &str) -> String {
        match self {
            Self::Local => Path::new(dir).join(name).display().to_string(),
            Self::Remote(_) => path::join(dir, name),
        }
    }

    fn info(&mut self, name: &str) -> Result<Option<Info>, Error> {
        match self {
            Self::Local => match fs::symlink_metadata(name) {
                Ok(m) => Ok(Some(Info {
                    dir: m.is_dir(),
                    size: m.len(),
                    modified: m.modified().ok(),
                })),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(io_error(e)),
            },
            Self::Remote(s) => Ok(s.lstat(name)?.map(|m| Info {
                dir: m.is_dir() && !m.symlink,
                size: m.size,
                modified: m.modified,
            })),
        }
    }

    fn move_new(&mut self, from: &str, to: &str) -> Result<(), Error> {
        match self {
            Self::Local => local::move_exclusive(Path::new(from), Path::new(to)).map_err(io_error),
            Self::Remote(s) => s.move_entry(from, to),
        }
    }

    fn move_numbered(&mut self, from: &str, to: &str, dir: bool) -> Result<(), Error> {
        for n in 1.. {
            let candidate = if dir {
                format!("{to} {n}")
            } else {
                numbered_path(Path::new(to), n)
                    .to_string_lossy()
                    .into_owned()
            };
            if self.info(&candidate)?.is_none() {
                return self.move_new(from, &candidate);
            }
        }
        unreachable!()
    }

    fn replace(&mut self, from: &str, to: &str) -> Result<(), Error> {
        let Self::Remote(s) = self else {
            return fs::rename(from, to).map_err(io_error);
        };
        // Some servers refuse to rename over an existing file. Keep the old
        // target until the source has reached its destination.
        let id = getrandom::u64().map_err(|e| Error::new(e.to_string()))?;
        let backup = path::join(&path::parent(to), &format!(".eftipi-{id:016x}"));
        if s.lstat(&backup)?.is_some() {
            return Err(Error::new("temporary name already in use"));
        }
        s.rename(to, &backup)?;
        if let Err(e) = s.move_entry(from, to) {
            if s.lstat(to).is_ok_and(|item| item.is_none()) && s.rename(&backup, to).is_ok() {
                return Err(e);
            }
            return Err(Error {
                message: format!("{e}. Original target kept at {backup}"),
                kind: e.kind,
            });
        }
        s.remove_file(&backup).map_err(|mut e| {
            e.message = format!("Moved, but could not remove backup {backup}: {e}");
            e
        })
    }

    fn children(&mut self, dir: &str) -> Result<Vec<String>, Error> {
        match self {
            Self::Local => fs::read_dir(dir)
                .map_err(io_error)?
                .map(|entry| {
                    entry
                        .map_err(io_error)?
                        .file_name()
                        .into_string()
                        .map_err(|_| Error::new("invalid file name"))
                })
                .collect(),
            Self::Remote(s) => Ok(s.list(dir)?.into_iter().map(|e| e.name).collect()),
        }
    }

    /// Returns false when a type mismatch leaves part of the source in place.
    fn merge(
        &mut self,
        from: &str,
        to: &str,
        log: &mut dyn FnMut(LogKind, String),
    ) -> Result<bool, Error> {
        let (src, dst) = match self {
            Self::Local => (
                fs::canonicalize(from).map_err(io_error)?,
                fs::canonicalize(to).map_err(io_error)?,
            ),
            Self::Remote(s) => (s.canonicalize(from)?.into(), s.canonicalize(to)?.into()),
        };
        if src.starts_with(&dst) || dst.starts_with(&src) {
            return Err(Error::new(
                "cannot merge a folder with itself or its parent",
            ));
        }
        let mut complete = true;
        for name in self.children(from)? {
            if matches!(name.as_str(), "" | "." | "..") || name.contains('/') {
                return Err(Error::new("invalid child name"));
            }
            let source = self.join(from, &name);
            let target = self.join(to, &name);
            if let Some(existing) = self.info(&target)? {
                let incoming = self
                    .info(&source)?
                    .ok_or_else(|| Error::new(format!("{source} is missing")))?;
                match (incoming.dir, existing.dir) {
                    (true, true) => complete &= self.merge(&source, &target, log)?,
                    (false, false) => self.replace(&source, &target)?,
                    _ => {
                        log(
                            LogKind::Error,
                            format!("Skipped {source}: file and folder types differ at {target}"),
                        );
                        complete = false;
                    }
                }
            } else {
                self.move_new(&source, &target)?;
            }
        }
        if !complete {
            return Ok(false);
        }
        match self {
            Self::Local => fs::remove_dir(from).map_err(io_error)?,
            Self::Remote(s) => {
                // A WebDAV collection DELETE can remove a whole tree. S3
                // prefixes without a marker disappear with the last file.
                if s.stat(from)?.is_none() {
                    return Ok(true);
                }
                if !s.list(from)?.is_empty() {
                    return Err(Error::new(format!("{from} is not empty")));
                }
                s.remove_dir(from)?;
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(batch: Batch) -> Option<Pending> {
        batch
            .run(Store::Local, |kind, text| {
                assert_ne!(kind, LogKind::Error, "{text}")
            })
            .unwrap()
    }

    #[test]
    fn move_rules_are_scoped_to_the_drag_and_item_type() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let target = dir.join("target");
        for base in [dir, &target] {
            fs::create_dir_all(base.join("folder")).unwrap();
            fs::write(base.join("same"), "old").unwrap();
            fs::write(base.join("different"), "old").unwrap();
        }
        fs::write(dir.join("same"), "new").unwrap();
        fs::write(dir.join("different"), "new contents").unwrap();
        let batch = || {
            Batch::new(
                dir.display().to_string(),
                target.display().to_string(),
                vec!["same".into(), "different".into(), "folder".into()],
            )
        };
        let mut file = run(batch()).unwrap();
        file.choice = Exists::OverwriteIfDifferentSize;
        file.all = true;
        let mut folder = run(file.decide()).unwrap();
        assert!(folder.source.dir);
        assert_eq!(fs::read(dir.join("same")).unwrap(), b"new");
        assert_eq!(fs::read(target.join("same")).unwrap(), b"old");
        assert!(!dir.join("different").exists());
        assert_eq!(fs::read(target.join("different")).unwrap(), b"new contents");
        folder.choice = Exists::Rename;
        assert!(run(folder.decide()).is_none());
        assert!(target.join("folder 1").is_dir());
        assert!(target.join("folder").is_dir());
        assert!(run(batch()).is_some());
    }

    #[test]
    fn merge_keeps_mismatched_children_and_moves_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let dest = dir.join("target");
        fs::create_dir_all(dir.join("docs/nested")).unwrap();
        fs::create_dir_all(dest.join("docs/nested/item")).unwrap();
        fs::write(dir.join("docs/nested/item"), "keep").unwrap();
        fs::write(dir.join("docs/nested/other"), "move").unwrap();
        let pending = run(Batch::new(
            dir.display().to_string(),
            dest.display().to_string(),
            vec!["docs".into()],
        ))
        .unwrap();
        let mut errors = Vec::new();
        pending
            .decide()
            .run(Store::Local, |kind, text| {
                if kind == LogKind::Error {
                    errors.push(text);
                }
            })
            .unwrap();
        assert_eq!(errors.len(), 1);
        assert_eq!(fs::read(dir.join("docs/nested/item")).unwrap(), b"keep");
        assert!(dest.join("docs/nested/item").is_dir());
        assert_eq!(fs::read(dest.join("docs/nested/other")).unwrap(), b"move");
    }

    #[test]
    fn changed_move_target_requires_a_new_decision() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let target = dir.join("target");
        fs::create_dir(&target).unwrap();
        fs::write(dir.join("file"), "incoming").unwrap();
        fs::write(target.join("file"), "old").unwrap();
        let batch = Batch::new(
            dir.display().to_string(),
            target.display().to_string(),
            vec!["file".into()],
        );
        let pending = run(batch).unwrap();
        fs::write(target.join("file"), "updated").unwrap();
        let mut updated = run(pending.decide()).unwrap();
        assert_eq!(updated.target.size, 7);
        updated.choice = Exists::Skip;
        fs::remove_file(target.join("file")).unwrap();
        assert!(run(updated.decide()).is_none());
        assert!(dir.join("file").exists());
        assert!(!target.join("file").exists());
    }

    #[test]
    fn merge_existing_folders_on_remote_servers() {
        use eftipi_remote::{
            FtpEncryption, Params,
            testserver::{FtpTestServer, S3TestServer, WebDavTestServer},
        };
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let ftp = FtpTestServer::start(dir, false);
        let dav = WebDavTestServer::start(dir);
        let s3 = S3TestServer::start(dir);
        for params in [
            Params::Ftp(ftp.params(FtpEncryption::Plain, &dir.join("certs"))),
            Params::WebDav(dav.params()),
            Params::S3(s3.params()),
        ] {
            let base = dir.join("bucket");
            let target = base.join("target/docs");
            fs::create_dir_all(base.join("docs")).unwrap();
            fs::create_dir_all(&target).unwrap();
            fs::write(base.join("docs/report.txt"), "incoming").unwrap();
            fs::write(target.join("report.txt"), "old").unwrap();
            fs::write(target.join("other"), "keep").unwrap();
            let connection = eftipi_remote::connect(&params).unwrap();
            let mut session = connection.open().unwrap();
            let mut execute = |batch: Batch| {
                batch
                    .run(Store::Remote(session.as_mut()), |kind, text| {
                        assert_ne!(kind, LogKind::Error, "{:?}: {text}", params.protocol());
                    })
                    .unwrap()
            };
            let pending = execute(Batch::new(
                "/bucket".into(),
                "/bucket/target".into(),
                vec!["docs".into()],
            ))
            .unwrap();
            assert!(pending.source.dir && pending.target.dir);
            assert!(execute(pending.decide()).is_none());
            assert_eq!(fs::read(target.join("report.txt")).unwrap(), b"incoming");
            assert_eq!(fs::read(target.join("other")).unwrap(), b"keep");
            assert!(!base.join("docs/report.txt").exists());
        }
    }
}
