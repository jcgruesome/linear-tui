//! Notes for a coding agent: remarks on issues, or on the whole view,
//! collected while reading and sent together as one prompt.
//!
//! [`add`] writes one; [`prompt`] is what they make together; [`send`]
//! hands them to the agent (into its pane, through herdr, or by the
//! clipboard) and [`discard`] drops them. [`not_taken`] keeps notes an
//! agent's pane could not take.
//! [`salvage`] keeps a prompt herdr could not take.

use super::Refusal;
use crate::core::entity::{Note, Notes, PluginRequest, Subject};
use crate::name::command;

/// What the notes use cases ask of herdr.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Hand the notes' prompt to the agent beside lineup.
    Deliver(PluginRequest),
}

/// Every prompt ends with this, so an agent that has never heard of
/// lineup can still look closer.
pub const HINT: &str = concat!(
    "`",
    command!(),
    " context` shows this view with the row under my cursor; \
`",
    command!(),
    " issue show|comment|status <ID>` and `",
    command!(),
    " issue create --team <key> --title <text>` \
act on Linear."
);

/// Where sent notes went.
#[derive(Debug, Clone, PartialEq)]
pub enum Delivery {
    /// Inside herdr: handed to the agent beside lineup by this request.
    Herdr(Request),
    /// Anywhere else: this text, for the clipboard.
    Clipboard(String),
    /// Paste this text into the agent's pane, unsubmitted. `sent` are the
    /// notes it carries, out of the list: they are gone once the agent has
    /// taken the text whole, and come back ([`not_taken`]) if it cannot.
    Pane { text: String, sent: Notes },
}

/// The agent's pane that is open, as the notes see it.
#[derive(Debug, Clone, PartialEq)]
pub struct PaneTarget {
    /// The issue whose agent the pane shows.
    pub identifier: String,
    pub state: PaneState,
}

/// Where the pane is in its life, as far as the notes care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneState {
    /// The attach has not answered: the agent's modes are not known yet.
    Opening,
    /// Open on a running agent; `bracketed_paste` when it takes a paste
    /// whole.
    Open { bracketed_paste: bool },
    /// The agent has exited, or the connection to it is gone.
    Ended,
    /// Notes sent earlier are on their way to the agent: it has not yet
    /// said it took them, whatever else the pane is doing.
    Pasting,
}

/// **Write a note** on an issue (`n`) or on the whole view (`N`).
///
/// Surrounding blank space is trimmed, and a note with nothing left is
/// dropped. Returns how many notes now wait to be sent, or `None` when the
/// note was dropped.
pub fn add(notes: &mut Notes, about: Option<Subject>, body: &str) -> Option<usize> {
    let body = body.trim();
    if body.is_empty() {
        return None;
    }
    notes.push(Note {
        about,
        body: body.to_string(),
    });
    Some(notes.len())
}

/// **The prompt the notes make**, whole and in parts.
///
/// The prompt opens with where the user is (`view`, e.g. `Engineering ›
/// Issues`), lists the notes in the order they were written — each naming
/// its issue by identifier and title, or "This view" — and ends with
/// [`HINT`]. A note of several lines stays inside its list item.
pub fn prompt(notes: &Notes, view: String) -> PluginRequest {
    let lines: Vec<String> = notes
        .iter()
        .map(|note| {
            let about = match &note.about {
                Some(subject) => format!("**{}** {}", subject.identifier, subject.title),
                None => "**This view**".to_string(),
            };
            let body = note.body.replace('\n', "\n  ");
            format!("- {about}: {body}")
        })
        .collect();
    let notes = lines.join("\n");
    let text =
        format!("My notes on what I am looking at in Lineup ({view}):\n\n{notes}\n\n({HINT})");
    PluginRequest::Prompt {
        text,
        notes,
        view,
        hint: HINT.to_string(),
    }
}

/// **Send the notes to my agent** (`Ctrl+S`), as one prompt.
///
/// With no notes there is nothing to send, and the user is told how to
/// write one. With an agent's pane open (`pane`), the agent in it gets the
/// notes, inside herdr too: the prompt is pasted into it, not submitted, so
/// the user reads it and presses Enter. That needs an agent that takes a
/// paste whole (bracketed paste): one that does not is not sent the notes,
/// and they are kept, since its lines would be submitted one by one. While
/// the pane is still opening (or open with nothing shown yet) the agent's
/// modes are not known, so the notes wait. A pane whose agent has exited, or
/// whose connection is gone, takes nothing, and the notes go where they go
/// with no pane: inside herdr the prompt is handed to the agent beside
/// lineup; anywhere else it goes to the clipboard, to paste into
/// whichever agent the user runs. Once sent, the notes are gone.
///
/// Notes pasted into a pane are not gone yet: they travel with the prompt
/// (`Delivery::Pane`), out of the list, so notes written or discarded
/// meanwhile are their own. Only once the agent's pane says it took the
/// prompt whole are they gone and the user told so. If it cannot (its agent
/// stopped taking a paste whole, its connection went, or the pane closed
/// before the paste began), the prompt goes to the clipboard and the user is
/// told that instead: nothing written is lost. A pane closed while the paste
/// is under way finishes it first, and says which it was: the agent gets the
/// whole prompt or none of it, and the answer says which. Until then more notes are not sent
/// to it: they wait, kept, so one paste never lands inside another.
///
/// Handing the notes to an agent is the person's alone. Asked through the
/// control channel (`control`: `lineup tui press` or `run`), sending is
/// refused before anything else, the notes kept and nothing pasted or
/// queued, wherever the prompt would reach an agent: inside herdr, where
/// herdr's plugin prompts the agent with it, and while an agent's pane is
/// open in lineup (`pane`, in any state), where the prompt would be
/// pasted into the agent or the person's next paste would go to it. Outside
/// herdr with no pane open the prompt only goes to the clipboard, which
/// reaches no agent until the person pastes it, so the control channel may
/// do that. Writing and discarding notes are never refused. Handing an issue
/// off (`build`) carries its notes to the new agent it starts, from the
/// control channel too: `lineup issue build --note` does as much from
/// the command line.
pub fn send(
    notes: &mut Notes,
    view: String,
    herdr: bool,
    pane: Option<&PaneTarget>,
    control: bool,
) -> Result<Delivery, Refusal> {
    if control && (herdr || pane.is_some()) {
        return Err(Refusal::KeyboardOnly);
    }
    if notes.is_empty() {
        return Err(Refusal::NoNotes);
    }
    let into_pane = match pane.map(|pane| (pane.state, &pane.identifier)) {
        Some((PaneState::Pasting, identifier)) => {
            return Err(Refusal::NotesOnTheirWay(identifier.clone()));
        }
        Some((PaneState::Opening, identifier)) => {
            return Err(Refusal::PaneOpening(identifier.clone()));
        }
        Some((
            PaneState::Open {
                bracketed_paste: false,
            },
            identifier,
        )) => return Err(Refusal::NoBracketedPaste(identifier.clone())),
        Some((
            PaneState::Open {
                bracketed_paste: true,
            },
            _,
        )) => true,
        Some((PaneState::Ended, _)) | None => false,
    };
    let request = prompt(notes, view);
    let sent = std::mem::take(notes);
    Ok(if into_pane {
        Delivery::Pane {
            text: salvage(&request).unwrap_or_default(),
            sent,
        }
    } else if herdr {
        Delivery::Herdr(Request::Deliver(request))
    } else {
        Delivery::Clipboard(salvage(&request).unwrap_or_default())
    })
}

/// **Keep notes the agent could not take.** Notes pasted into an agent's
/// pane (`sent`) that it did not take whole come back to the list, in front
/// of any written since and in their order, so they can be sent again; their
/// prompt goes to the clipboard too, so nothing written is lost. Returns how
/// many notes now wait.
pub fn not_taken(notes: &mut Notes, sent: Notes) -> usize {
    notes.put_back(sent);
    notes.len()
}

/// **Discard the notes** unsent. Returns how many there were.
pub fn discard(notes: &mut Notes) -> usize {
    let count = notes.len();
    notes.clear();
    count
}

/// **Keep a prompt herdr could not take.** When handing notes to herdr
/// fails, their prompt is what goes to the clipboard instead, so nothing
/// written is lost. Other builds carry no text worth keeping.
pub fn salvage(request: &PluginRequest) -> Option<String> {
    match request {
        PluginRequest::Prompt { text, .. } => Some(text.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eng_42() -> Option<Subject> {
        Some(Subject {
            identifier: "ENG-42".into(),
            title: "Checkout fails".into(),
        })
    }

    /// A note on ENG-42 and a note on the view.
    fn two_notes() -> Notes {
        let mut notes = Notes::default();
        add(&mut notes, eng_42(), "reproduce first\nthen fix");
        add(&mut notes, None, "the top three are one bug");
        notes
    }

    // ------------------------------------------------------------- add

    /// Blank space around a note is trimmed, and the count is returned.
    #[test]
    fn a_note_is_trimmed_and_counted() {
        let mut notes = Notes::default();
        assert_eq!(add(&mut notes, None, "  look here \n"), Some(1));
        assert_eq!(notes.iter().next().unwrap().body, "look here");
        assert_eq!(add(&mut notes, eng_42(), "and here"), Some(2));
    }

    /// A note of nothing but blank space is dropped.
    #[test]
    fn a_blank_note_is_dropped() {
        let mut notes = Notes::default();
        assert_eq!(add(&mut notes, None, "  \n "), None);
        assert!(notes.is_empty());
    }

    // ---------------------------------------------------------- prompt

    /// The prompt says where the user is, then lists the notes in order,
    /// each naming its issue or the view.
    #[test]
    fn the_prompt_names_the_view_and_each_notes_issue() {
        let PluginRequest::Prompt {
            text, notes, view, ..
        } = prompt(&two_notes(), "Engineering › Issues".into())
        else {
            panic!("notes make a prompt");
        };
        assert_eq!(view, "Engineering › Issues");
        assert_eq!(
            notes,
            "- **ENG-42** Checkout fails: reproduce first\n  then fix\n\
             - **This view**: the top three are one bug"
        );
        assert!(
            text.starts_with("My notes on what I am looking at in Lineup (Engineering › Issues):")
        );
    }

    /// Every prompt ends with the hint on lineup's own commands.
    #[test]
    fn the_prompt_ends_with_the_hint() {
        let PluginRequest::Prompt { text, hint, .. } = prompt(&two_notes(), "Views".into()) else {
            panic!("notes make a prompt");
        };
        assert!(text.ends_with(&format!("({HINT})")));
        assert_eq!(hint, HINT);
    }

    // ------------------------------------------------------------ send

    /// Outside herdr the prompt goes to the clipboard, and the notes are gone.
    #[test]
    fn outside_herdr_the_notes_go_to_the_clipboard() {
        let mut notes = two_notes();
        let Ok(Delivery::Clipboard(text)) = send(&mut notes, "Views".into(), false, None, false)
        else {
            panic!("expected the clipboard");
        };
        assert!(text.contains("**ENG-42**"));
        assert!(notes.is_empty());
    }

    /// Inside herdr the prompt is handed to the plugin, and the notes are gone.
    #[test]
    fn inside_herdr_the_notes_are_handed_to_the_agent() {
        let mut notes = two_notes();
        let delivery = send(&mut notes, "Views".into(), true, None, false);
        assert!(matches!(
            delivery,
            Ok(Delivery::Herdr(Request::Deliver(
                PluginRequest::Prompt { .. }
            )))
        ));
        assert!(notes.is_empty());
    }

    /// With no notes, nothing is sent and the user is told how to write one.
    #[test]
    fn with_no_notes_there_is_nothing_to_send() {
        assert_eq!(
            send(&mut Notes::default(), "Views".into(), false, None, false),
            Err(Refusal::NoNotes)
        );
    }

    // ---------------------------------------------- send, with a pane open

    /// A pane on ENG-42 in `state`.
    fn pane(state: PaneState) -> PaneTarget {
        PaneTarget {
            identifier: "ENG-42".into(),
            state,
        }
    }

    /// With a pane open on an agent that takes a paste whole, the notes are
    /// pasted into it, and travel with the prompt: out of the list, kept
    /// until the agent has taken them.
    #[test]
    fn with_a_pane_open_the_notes_travel_with_the_prompt_into_its_agent() {
        let mut notes = two_notes();
        let open = pane(PaneState::Open {
            bracketed_paste: true,
        });
        let Ok(Delivery::Pane { text, sent }) =
            send(&mut notes, "Views".into(), false, Some(&open), false)
        else {
            panic!("expected the pane");
        };
        assert!(text.contains("**ENG-42**"), "{text}");
        assert_eq!(sent.len(), 2);
        assert!(notes.is_empty());
    }

    /// While a prompt is on its way to the pane's agent, the notes are not
    /// sent, and are kept.
    #[test]
    fn while_a_prompt_is_on_its_way_the_notes_wait() {
        let mut notes = two_notes();
        let refusal = send(
            &mut notes,
            "Views".into(),
            true,
            Some(&pane(PaneState::Pasting)),
            false,
        )
        .unwrap_err();
        assert_eq!(refusal, Refusal::NotesOnTheirWay("ENG-42".into()));
        assert_eq!(
            refusal.to_string(),
            "ENG-42's agent is still taking the last notes: send these once it has"
        );
        assert_eq!(notes.len(), 2);
    }

    /// The pane comes before herdr: inside herdr too, the agent in the pane gets the notes.
    #[test]
    fn the_pane_comes_before_herdr() {
        let open = pane(PaneState::Open {
            bracketed_paste: true,
        });
        assert!(matches!(
            send(&mut two_notes(), "Views".into(), true, Some(&open), false),
            Ok(Delivery::Pane { .. })
        ));
    }

    /// An agent that does not take a paste whole is not sent the notes, and they are kept.
    #[test]
    fn an_agent_that_does_not_take_a_paste_whole_is_not_sent_the_notes() {
        let mut notes = two_notes();
        let open = pane(PaneState::Open {
            bracketed_paste: false,
        });
        let refusal = send(&mut notes, "Views".into(), false, Some(&open), false).unwrap_err();
        assert_eq!(refusal, Refusal::NoBracketedPaste("ENG-42".into()));
        assert_eq!(
            refusal.to_string(),
            "ENG-42's agent does not take a paste whole, so the notes were not sent: \
             their lines would be submitted one by one"
        );
        assert_eq!(notes.len(), 2);
    }

    /// While the pane opens, the notes wait.
    #[test]
    fn while_the_pane_opens_the_notes_wait() {
        let mut notes = two_notes();
        let refusal = send(
            &mut notes,
            "Views".into(),
            false,
            Some(&pane(PaneState::Opening)),
            false,
        )
        .unwrap_err();
        assert_eq!(refusal, Refusal::PaneOpening("ENG-42".into()));
        assert_eq!(
            refusal.to_string(),
            "ENG-42's terminal is still opening: send the notes once it shows"
        );
        assert_eq!(notes.len(), 2);
    }

    /// A pane whose agent has ended does not take the notes: they go where they go with no pane.
    #[test]
    fn a_pane_whose_agent_has_ended_does_not_take_the_notes() {
        let ended = pane(PaneState::Ended);
        assert!(matches!(
            send(&mut two_notes(), "Views".into(), false, Some(&ended), false),
            Ok(Delivery::Clipboard(_))
        ));
        assert!(matches!(
            send(&mut two_notes(), "Views".into(), true, Some(&ended), false),
            Ok(Delivery::Herdr(_))
        ));
    }

    /// With no notes, a pane changes nothing.
    #[test]
    fn with_no_notes_a_pane_changes_nothing() {
        let open = pane(PaneState::Open {
            bracketed_paste: true,
        });
        assert_eq!(
            send(
                &mut Notes::default(),
                "Views".into(),
                false,
                Some(&open),
                false
            ),
            Err(Refusal::NoNotes)
        );
    }

    // ------------------------------------------------------- not_taken

    /// Notes the agent could not take come back, in front of the notes
    /// written since, in their order.
    #[test]
    fn notes_the_agent_could_not_take_come_back_before_those_written_since() {
        let mut sent = two_notes();
        let mut notes = Notes::default();
        let Ok(Delivery::Pane { sent: carried, .. }) = send(
            &mut sent,
            "Views".into(),
            false,
            Some(&pane(PaneState::Open {
                bracketed_paste: true,
            })),
            false,
        ) else {
            panic!("expected the pane");
        };
        add(&mut notes, None, "written since");
        assert_eq!(not_taken(&mut notes, carried), 3);
        let bodies: Vec<&str> = notes.iter().map(|note| note.body.as_str()).collect();
        assert_eq!(
            bodies,
            [
                "reproduce first\nthen fix",
                "the top three are one bug",
                "written since"
            ]
        );
    }

    // ------------------------------------------ send, from the control channel

    /// A pane open on an agent that takes a paste whole.
    fn open_pane() -> PaneTarget {
        pane(PaneState::Open {
            bracketed_paste: true,
        })
    }

    /// From the control channel, the notes are not handed to herdr's agent:
    /// sending is refused, and the notes are kept.
    #[test]
    fn the_control_channel_cannot_hand_the_notes_to_herdrs_agent() {
        let mut notes = two_notes();
        assert_eq!(
            send(&mut notes, "Views".into(), true, None, true),
            Err(Refusal::KeyboardOnly)
        );
        assert_eq!(notes.len(), 2);
    }

    /// From the control channel, the notes are not sent while an agent's
    /// pane is open, whatever the route: they are kept.
    #[test]
    fn the_control_channel_cannot_send_the_notes_while_a_pane_is_open() {
        for herdr in [false, true] {
            let mut notes = two_notes();
            assert_eq!(
                send(&mut notes, "Views".into(), herdr, Some(&open_pane()), true),
                Err(Refusal::KeyboardOnly),
                "herdr {herdr}"
            );
            assert_eq!(notes.len(), 2, "herdr {herdr}");
        }
    }

    /// From the control channel, the notes are not sent into a pane in any
    /// state, so nothing is pasted, and they are kept.
    #[test]
    fn the_control_channel_cannot_send_the_notes_to_a_pane_in_any_state() {
        for state in [
            PaneState::Opening,
            PaneState::Open {
                bracketed_paste: true,
            },
            PaneState::Open {
                bracketed_paste: false,
            },
            PaneState::Ended,
            PaneState::Pasting,
        ] {
            let mut notes = two_notes();
            assert_eq!(
                send(&mut notes, "Views".into(), false, Some(&pane(state)), true),
                Err(Refusal::KeyboardOnly),
                "{state:?}"
            );
            assert_eq!(notes.len(), 2, "{state:?}");
        }
    }

    /// From the control channel, sending to an agent is refused before
    /// anything else, with no notes too.
    #[test]
    fn the_control_channels_send_to_an_agent_is_refused_before_any_other_answer() {
        assert_eq!(
            send(&mut Notes::default(), "Views".into(), true, None, true),
            Err(Refusal::KeyboardOnly)
        );
    }

    /// Outside herdr with no pane open, the control channel may copy the
    /// notes to the clipboard: they reach no agent.
    #[test]
    fn the_control_channel_may_copy_the_notes_outside_herdr_with_no_pane() {
        let mut notes = two_notes();
        assert!(matches!(
            send(&mut notes, "Views".into(), false, None, true),
            Ok(Delivery::Clipboard(_))
        ));
        assert!(notes.is_empty());
    }

    /// The person sends the notes on every route, a pane open or not.
    #[test]
    fn the_person_sends_the_notes_on_every_route() {
        for (herdr, pane_open) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut notes = two_notes();
            let open = pane_open.then(open_pane);
            assert!(
                send(&mut notes, "Views".into(), herdr, open.as_ref(), false).is_ok(),
                "herdr {herdr} pane {pane_open}"
            );
        }
    }

    // ------------------------------------------------- discard, salvage

    /// Discarding drops every note and says how many there were.
    #[test]
    fn discarding_drops_every_note() {
        let mut notes = two_notes();
        assert_eq!(discard(&mut notes), 2);
        assert!(notes.is_empty());
        assert_eq!(discard(&mut notes), 0);
    }

    /// A prompt herdr could not take is kept for the clipboard; a pane
    /// focus has nothing to keep.
    #[test]
    fn a_prompt_herdr_refused_is_kept_for_the_clipboard() {
        let request = prompt(&two_notes(), "Views".into());
        assert!(salvage(&request).is_some_and(|t| t.contains("ENG-42")));
        assert_eq!(salvage(&PluginRequest::Focus { pane: "p".into() }), None);
    }
}
