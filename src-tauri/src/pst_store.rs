//! Satu pintu untuk dua format PST: Unicode (Outlook 2003 ke atas) dan ANSI (97-2002).
use outlook_pst::messaging::attachment::{AnsiAttachment, Attachment, UnicodeAttachment};
use outlook_pst::messaging::message::{AnsiMessage, Message, UnicodeMessage};
use outlook_pst::messaging::store::{AnsiStore, EntryId, Store, UnicodeStore};
use outlook_pst::ndb::node_id::NodeId;
use outlook_pst::{AnsiPstFile, UnicodePstFile};
use std::path::Path;
use std::rc::Rc;

#[derive(Clone)]
pub enum PstStore {
    Unicode(Rc<UnicodeStore>),
    Ansi(Rc<AnsiStore>),
}

#[derive(Clone)]
pub enum PstMessage {
    Unicode(Rc<UnicodeMessage>),
    Ansi(Rc<AnsiMessage>),
}

impl PstStore {
    /// Coba Unicode dulu, lalu ANSI.
    pub fn open(path: &Path) -> Result<PstStore, String> {
        let e = |e: std::io::Error| format!("Berkas PST tidak bisa dibaca: {e}");
        match UnicodePstFile::open(path) {
            Ok(f) => Ok(PstStore::Unicode(UnicodeStore::read(Rc::new(f)).map_err(e)?)),
            Err(first) => match AnsiPstFile::open(path) {
                Ok(f) => Ok(PstStore::Ansi(AnsiStore::read(Rc::new(f)).map_err(e)?)),
                Err(_) => Err(e(first)),
            },
        }
    }
    pub fn store(&self) -> Rc<dyn Store> {
        match self {
            PstStore::Unicode(s) => s.clone(),
            PstStore::Ansi(s) => s.clone(),
        }
    }
    pub fn message(&self, eid: &EntryId) -> std::io::Result<PstMessage> {
        match self {
            PstStore::Unicode(s) => UnicodeMessage::read(s.clone(), eid, None).map(PstMessage::Unicode),
            PstStore::Ansi(s) => AnsiMessage::read(s.clone(), eid, None).map(PstMessage::Ansi),
        }
    }
}

impl PstMessage {
    pub fn message(&self) -> Rc<dyn Message> {
        match self {
            PstMessage::Unicode(m) => m.clone(),
            PstMessage::Ansi(m) => m.clone(),
        }
    }
    pub fn attachment(&self, id: NodeId) -> std::io::Result<Rc<dyn Attachment>> {
        Ok(match self {
            PstMessage::Unicode(m) => UnicodeAttachment::read(m.clone(), id, None)?,
            PstMessage::Ansi(m) => AnsiAttachment::read(m.clone(), id, None)?,
        })
    }
}
