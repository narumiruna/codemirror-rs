//! Replay timestamped shared effects from the pinned Collab and state packages.

use std::{ptr, time::UNIX_EPOCH};

use codemirror_rs::{
    Assoc, Change, ChangeDesc, ChangeSet, EditorSelection, EditorState, Extension, MapMode,
    StateEffectType, StateField, Text, Transaction,
    collab::{
        Collab, CollabConfig, CollabError, Update, collab, get_synced_version, receive_updates,
        sendable_updates,
    },
};
use serde_json::{Value, json};

const SOURCE: &str = "é🦊x";
const EXPLICIT_TIME: u64 = 19;

type Marker = (&'static str, usize, u64);

#[test]
fn installed_collab_publishes_timestamped_shared_effects() {
    replay(false);
}

#[test]
fn standalone_collab_publishes_timestamped_shared_effects() {
    replay(true);
}

fn replay(standalone: bool) {
    let request = StateEffectType::<(&str, usize)>::new();
    let mark = StateEffectType::with_mapping(map_mark);
    let markers = StateField::new(|_| Ok(Vec::<Marker>::new()), {
        let mark = mark.clone();
        move |previous: &Vec<Marker>, update| {
            Ok(previous
                .iter()
                .filter_map(|item| map_mark(item, update.changes()))
                .chain(
                    update
                        .transaction()
                        .effects()
                        .iter()
                        .filter_map(|e| e.get(&mark).copied()),
                )
                .collect())
        }
    });
    let share = {
        let (request, mark) = (request.clone(), mark.clone());
        move |tr: &Transaction| {
            tr.effects()
                .iter()
                .filter_map(|effect| {
                    let &(label, pos) = effect.get(&request)?;
                    Some(mark.of((label, pos, tr.time()?)))
                })
                .collect()
        }
    };
    let create = |extension: Extension| {
        let mut state = EditorState::with_extensions(
            SOURCE,
            Extension::group([extension, markers.extension()]),
        )
        .unwrap();
        state.set_selection(cursor(SOURCE.len())).unwrap();
        state
    };
    let mut sender = if standalone {
        let state = create(Extension::default());
        let session = Collab::new("a", 7, &state).with_shared_effects(share);
        Client {
            state,
            session: Some(session),
        }
    } else {
        Client {
            state: create(collab(CollabConfig::new("a", 7).with_shared_effects(share))),
            session: None,
        }
    };
    let mut peer = Client {
        state: create(collab(CollabConfig::new("b", 7))),
        session: None,
    };
    let mut confirmed = Text::new(SOURCE);
    let mut initial = Vec::<Update>::new();
    let mut automatic = None;
    let snapshot = |client: &Client, confirmed: &Text| {
        let state = &client.state;
        let mut base = confirmed.clone();
        let pending: Vec<_> = client
            .queue()
            .iter()
            .map(|update| {
                let time = update.origin().unwrap().time().unwrap();
                let changes = update.changes().to_utf16_json(&base).unwrap();
                update.apply_to(&mut base).unwrap();
                let marks: Vec<_> = update
                    .effects()
                    .iter()
                    .map(|effect| {
                        let item = effect.get(&mark).unwrap();
                        assert_eq!(item.2, time);
                        show_mark(item, &base)
                    })
                    .collect();
                json!([changes, time_label(time), marks])
            })
            .collect();
        assert_eq!(&base, state.text());
        let marks: Vec<_> = state
            .context()
            .field(&markers)
            .unwrap()
            .unwrap()
            .iter()
            .map(|item| show_mark(item, state.text()))
            .collect();
        json!({"text": state.text().as_str(), "version": client.version(), "pending": pending,
            "cursor": utf16(state.text(), state.selection().main().head()), "marks": marks})
    };

    for line in include_str!("fixtures/collab_origin_timestamp.jsonl").lines() {
        let expected: Value = serde_json::from_str(line).unwrap();
        let name = expected["name"].as_str().unwrap();
        let before = epoch_millis();
        match name {
            "automatic effect" => sender.local(
                Transaction::default().with_effects([request.of(("automatic", SOURCE.len() - 1))]),
            ),
            "explicit edit" => sender.local(
                Transaction::new(change(SOURCE.len(), "!"))
                    .with_selection(cursor(SOURCE.len() + 1))
                    .with_time(EXPLICIT_TIME)
                    .with_effects([request.of(("explicit", SOURCE.len() + 1))]),
            ),
            "peer edit" => {
                let remote = Update::new("c", change(0, "β"), confirmed.len()).unwrap();
                sender.receive(std::slice::from_ref(&remote)).unwrap();
                peer.receive(std::slice::from_ref(&remote)).unwrap();
                remote.apply_to(&mut confirmed).unwrap();
            }
            "publish and acknowledge" => {
                let echoes = sender.queue();
                let before = snapshot(&sender, &confirmed);
                let wrong =
                    Update::new("a", change(confirmed.len(), "?"), confirmed.len()).unwrap();
                assert_eq!(
                    sender.receive(&[echoes[0].clone(), wrong]),
                    Err(CollabError::MismatchedAcknowledgement)
                );
                assert_eq!(snapshot(&sender, &confirmed), before);
                sender.receive(&echoes).unwrap();
                peer.receive(&echoes).unwrap();
                for update in &echoes {
                    update.apply_to(&mut confirmed).unwrap();
                }
                let delivered = peer.state.context().field(&markers).unwrap().unwrap();
                assert_eq!(
                    [delivered[0].2, delivered[1].2],
                    [automatic.unwrap(), EXPLICIT_TIME]
                );
            }
            _ => panic!("unexpected stage: {name}"),
        }
        assert_eq!(
            json!({"name": name, "sender": snapshot(&sender, &confirmed),
            "peer": snapshot(&peer, &confirmed)}),
            expected,
            "standalone={standalone}: {name}"
        );
        let queue = sender.queue();
        for (original, current) in initial.iter().zip(&queue) {
            assert!(ptr::eq(
                original.origin().unwrap(),
                current.origin().unwrap()
            ));
        }
        if name == "automatic effect" {
            automatic = queue[0].origin().unwrap().time();
            assert!((before..=epoch_millis()).contains(&automatic.unwrap()));
        }
        if matches!(name, "automatic effect" | "explicit edit") {
            initial = queue;
        }
    }
}

struct Client {
    state: EditorState,
    session: Option<Collab>,
}

impl Client {
    fn local(&mut self, tr: Transaction) {
        match &mut self.session {
            Some(session) => session.apply_local(&mut self.state, tr).unwrap(),
            None => self.state.update(tr).unwrap(),
        }
    }

    fn receive(&mut self, updates: &[Update]) -> Result<(), CollabError> {
        let version = self.version();
        match &mut self.session {
            Some(session) => session.receive_updates(&mut self.state, version, updates),
            None => {
                let tr = receive_updates(&self.state, version, updates)?;
                self.state.update(tr).map_err(CollabError::from)
            }
        }
    }

    fn version(&self) -> usize {
        self.session.as_ref().map_or_else(
            || get_synced_version(&self.state).unwrap(),
            Collab::synced_version,
        )
    }

    fn queue(&self) -> Vec<Update> {
        self.session.as_ref().map_or_else(
            || sendable_updates(&self.state).unwrap(),
            |session| session.sendable_updates().to_vec(),
        )
    }
}

fn change(pos: usize, insert: &str) -> ChangeSet {
    ChangeSet::single(Change::new(pos..pos, insert)).unwrap()
}

fn cursor(pos: usize) -> EditorSelection {
    EditorSelection::single(pos, pos)
}

fn map_mark(&(label, pos, time): &Marker, changes: &ChangeDesc) -> Option<Marker> {
    Some((
        label,
        changes.map_pos(pos, Assoc::After, MapMode::Simple)?,
        time,
    ))
}

fn show_mark(&(label, pos, time): &Marker, text: &Text) -> Value {
    json!([label, utf16(text, pos), time_label(time)])
}

fn utf16(text: &Text, byte: usize) -> usize {
    text.slice_string(0..byte).unwrap().encode_utf16().count()
}

fn time_label(time: u64) -> Value {
    if time == EXPLICIT_TIME {
        json!(time)
    } else {
        json!("auto")
    }
}

fn epoch_millis() -> u64 {
    UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_millis()
        .try_into()
        .unwrap()
}
