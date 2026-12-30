//! What the engine needs of yrs. Each of these lost or moved someone's text: the first two before
//! 0.28, and the others without `patches/yrs`.

use yrs::types::Attrs;
use yrs::types::text::YChange;
use yrs::undo::{Options as UndoOptions, UndoManager};
use yrs::updates::decoder::Decode;
use yrs::{
    Any, ClientID, Doc, GetString, ID, OffsetKind, Options, ReadTxn, StateVector, Text, Transact,
    Update, XmlElementPrelim, XmlFragment, XmlFragmentRef, XmlOut, XmlTextPrelim,
};

fn doc(client: u64) -> Doc {
    let options = Options {
        client_id: ClientID::new(client),
        offset_kind: OffsetKind::Utf16,
        ..Default::default()
    };
    Doc::with_options(options)
}

fn undo_by_claude(doc: &Doc, root: &XmlFragmentRef) -> UndoManager<()> {
    let options = UndoOptions { capture_timeout_millis: 0, ..Default::default() };
    let mut undo = UndoManager::with_options(options);
    undo.expand_scope(doc, root);
    undo.include_origin("claude");
    undo
}

fn sync(from: &Doc, to: &Doc) {
    let known = to.transact().state_vector();
    let update = from.transact().encode_state_as_update_v1(&known);
    to.transact_mut().apply_update(Update::decode_v1(&update).unwrap()).unwrap();
}

#[test]
fn a_block_goes_first_whoever_made_the_document() {
    // The document has blocks from a client with a smaller id.
    let (one, two) = (doc(1), doc(2));
    let root = one.get_or_insert_xml_fragment("content");
    root.insert(&mut one.transact_mut(), 0, XmlElementPrelim::empty("old"));
    sync(&one, &two);
    let root = two.get_or_insert_xml_fragment("content");
    root.insert(&mut two.transact_mut(), 0, XmlElementPrelim::empty("new"));
    assert_eq!(root.get_string(&two.transact()), "<new></new><old></old>");
}

#[test]
fn a_deletion_arrives_when_its_first_part_is_already_gone() {
    let (one, two) = (doc(1), doc(2));
    let root = one.get_or_insert_xml_fragment("content");
    for text in ["a", "b", "c"] {
        let mut txn = one.transact_mut();
        let block = root.push_back(&mut txn, XmlElementPrelim::empty("block"));
        block.push_back(&mut txn, XmlTextPrelim::new(text));
    }
    sync(&one, &two);
    // The first thing that goes in one deletion is in a block that the other one deletes.
    let other = two.get_or_insert_xml_fragment("content");
    {
        let mut txn = two.transact_mut();
        let block = other.get(&txn, 0).and_then(XmlOut::into_xml_element).unwrap();
        block.remove_range(&mut txn, 0, 1);
        other.remove_range(&mut txn, 1, 2);
    }
    root.remove_range(&mut one.transact_mut(), 0, 1);
    sync(&two, &one);
    assert_eq!(root.get_string(&one.transact()), "");
}

#[test]
fn undoing_twice_keeps_the_text_that_was_there() {
    // The order in which the parts came back was random, and what came back could go again.
    for _ in 0..50 {
        let doc = doc(1);
        let root = doc.get_or_insert_xml_fragment("content");
        let block = root.push_back(&mut doc.transact_mut(), XmlElementPrelim::empty("block"));
        let text = block.push_back(&mut doc.transact_mut(), XmlTextPrelim::new("old"));
        let mut undo = undo_by_claude(&doc, &root);
        text.insert(&mut doc.transact_mut_with("claude"), 0, "new ");
        root.remove_range(&mut doc.transact_mut_with("claude"), 0, 1);
        assert!(undo.undo_blocking());
        assert_eq!(root.get_string(&doc.transact()), "<block>new old</block>");
        assert!(undo.undo_blocking());
        assert_eq!(root.get_string(&doc.transact()), "<block>old</block>");
    }
}

#[test]
fn formats_are_written_in_the_order_they_are_given() {
    // It was random, and so was what stayed when one of two writers' formats was undone.
    let names = ["strong", "comment", "code", "link"];
    for _ in 0..50 {
        let doc = doc(1);
        let root = doc.get_or_insert_xml_fragment("content");
        let text = root.push_back(&mut doc.transact_mut(), XmlTextPrelim::new("word"));
        let formats: Attrs = names.map(|name| (name.into(), Any::from(true))).into_iter().collect();
        text.format(&mut doc.transact_mut(), 0, 4, formats);
        let piece = text.diff(&doc.transact(), YChange::identity).remove(0);
        let read: Vec<_> = piece.attributes.unwrap().keys().map(ToString::to_string).collect();
        assert_eq!(read, names);
    }
}

#[test]
fn undoing_keeps_the_words_of_others() {
    let doc = doc(1);
    let root = doc.get_or_insert_xml_fragment("test");
    let options = UndoOptions { keep_others: Some(&["row"]), ..Default::default() };
    let mut undo = UndoManager::<()>::with_options(options);
    undo.expand_scope(&doc, &root);
    undo.include_origin("claude");
    let texts: Vec<_> = {
        let mut txn = doc.transact_mut_with("claude");
        let mut texts = Vec::new();
        for (index, words) in ["one", "two"].into_iter().enumerate() {
            let row = root.insert(&mut txn, index as u32, XmlElementPrelim::empty("row"));
            for _ in 0..2 {
                let cell = row.push_back(&mut txn, XmlElementPrelim::empty("cell"));
                texts.push(cell.push_back(&mut txn, XmlTextPrelim::new(words)));
            }
        }
        texts
    };
    texts[1].insert(&mut doc.transact_mut(), 3, " more");
    assert!(undo.undo_blocking());
    // The row that someone wrote in stays whole, and the other one goes.
    let left = root.get_string(&doc.transact());
    assert_eq!(left, "<row><cell></cell><cell> more</cell></row>");

    // In a row that someone else made, only what was added goes, with nothing left of it.
    let row = root.insert(&mut doc.transact_mut(), 1, XmlElementPrelim::empty("row"));
    row.push_back(&mut doc.transact_mut(), XmlTextPrelim::new("mine"));
    undo.reset();
    {
        let mut txn = doc.transact_mut_with("claude");
        let cell = row.push_back(&mut txn, XmlElementPrelim::empty("cell"));
        cell.push_back(&mut txn, XmlTextPrelim::new("three"));
    }
    assert!(undo.undo_blocking());
    assert!(root.get_string(&doc.transact()).ends_with("<row>mine</row>"));
}

#[test]
fn a_step_that_is_not_open_is_passed_over() {
    let doc = doc(1);
    let text = doc.get_or_insert_text("test");
    let mut undo = UndoManager::<()>::with_options(UndoOptions::default());
    undo.expand_scope(&doc, &text);
    for words in ["one ", "two ", "three "] {
        undo.reset();
        text.push(&mut doc.transact_mut(), words);
    }
    assert_eq!(undo.undo_open(|index| index < 2, |_| true, "", "note"), Some(true));
    assert_eq!(text.get_string(&doc.transact()), "one three ");
    assert_eq!(undo.undo_stack().len(), 2);
    assert_eq!(undo.undo_open(|_| false, |_| true, "", "note"), None);
    // It is there again once it counts, in its place.
    assert_eq!(undo.undo_open(|_| true, |_| true, "", "note"), Some(true));
    assert_eq!(text.get_string(&doc.transact()), "one ");
    assert_eq!(undo.undo_open(|_| true, |_| true, "", "note"), Some(true));
    assert_eq!(text.get_string(&doc.transact()), "");
}

#[test]
fn what_another_peer_deleted_and_brought_back_goes_with_its_step() {
    let (doc, page) = (doc(1), doc(2));
    let (text, seen) = (doc.get_or_insert_text("test"), page.get_or_insert_text("test"));
    let mut undo = UndoManager::<()>::with_options(UndoOptions::default());
    undo.expand_scope(&doc, &text);
    text.push(&mut doc.transact_mut(), "forty");
    let send = |from: &Doc, to: &Doc| {
        let update = from.transact().encode_state_as_update_v1(&StateVector::default());
        to.transact_mut_with("peer").apply_update(Update::decode_v1(&update).unwrap()).unwrap();
    };
    send(&doc, &page);
    let mut theirs = UndoManager::<()>::with_options(UndoOptions::default());
    theirs.expand_scope(&page, &seen);
    // They take a part out and bring it back, twice over.
    for _ in 0..2 {
        seen.remove_range(&mut page.transact_mut(), 2, 2);
        theirs.undo_blocking();
    }
    send(&page, &doc);
    assert_eq!(text.get_string(&doc.transact()), "forty");
    let id = |client: u64, clock| ID::new(ClientID::new(client), clock);
    undo.count_copies(&[(id(2, 0), 2, id(2, 2)), (id(1, 2), 2, id(2, 0))]);
    assert!(undo.undo_blocking());
    assert_eq!(text.get_string(&doc.transact()), "");
}

#[test]
fn what_was_agreed_to_goes_with_its_block_or_stays_whole() {
    // The words of the first step are in a block of its own, or in one that was there.
    for is_own in [true, false] {
        let doc = doc(1);
        let root = doc.get_or_insert_xml_fragment("test");
        let mut undo = UndoManager::<()>::with_options(UndoOptions {
            keep_others: Some(&[]),
            ..Default::default()
        });
        undo.expand_scope(&doc, &root);
        undo.include_origin("claude");
        let make = |origin| {
            let mut txn = doc.transact_mut_with(origin);
            let block = root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
            block.push_back(&mut txn, XmlTextPrelim::new("On "))
        };
        let text = make(if is_own { "claude" } else { "person" });
        text.push(&mut doc.transact_mut_with("claude"), "Tuesday");
        undo.reset();
        text.push(&mut doc.transact_mut_with("claude"), "Thursday");
        make("person");
        // Agreed to: the page keeps the first T, and takes the rest of the old word and the new T.
        text.remove_range(&mut doc.transact_mut_with("person"), 4, 7);
        assert!(text.get_string(&doc.transact()).starts_with("On Thursday"));
        assert_eq!(undo.undo_open(|index| index == 0, |_| true, "", "note"), Some(is_own));
        let left = root.get_string(&doc.transact());
        let words = if is_own { "" } else { "<paragraph>On Thursday</paragraph>" };
        assert_eq!(left, format!("{words}<paragraph>On </paragraph>"));
    }
}

#[test]
fn words_that_someone_changed_since_stay_as_they_left_them() {
    // Monday was changed to Tuesday, and then someone took out `len` letters from `at` and put others in.
    for (at, len, words, result) in [
        (3, 7, "Friday", "On Friday, they say"),
        (3, 7, "Monday", "On Monday, they say"),
        (4, 2, "", "On Monday, they say"),
        (4, 2, "xx", "On Txxsday, they say"),
        (5, 0, "x", "On Tuxesday, they say"),
        (3, 7, "", "On , they say"),
        (10, 0, " at noon", "On Monday at noon, they say"),
    ] {
        let doc = doc(1);
        let text = doc.get_or_insert_text("test");
        let options = UndoOptions { keep_others: Some(&[]), ..Default::default() };
        let mut undo = UndoManager::<()>::with_options(options);
        undo.expand_scope(&doc, &text);
        undo.include_origin("claude");
        text.push(&mut doc.transact_mut(), "On Monday, they say");
        {
            let mut txn = doc.transact_mut_with("claude");
            text.remove_range(&mut txn, 3, 3);
            text.insert(&mut txn, 3, "Tues");
        }
        {
            let mut txn = doc.transact_mut();
            text.remove_range(&mut txn, at, len);
            text.insert(&mut txn, at, words);
        }
        let before = text.get_string(&doc.transact());
        let is_undone = undo.undo_open(|_| true, |_| true, "", "note");
        assert_eq!(text.get_string(&doc.transact()), result);
        assert_eq!(is_undone, Some(before != result));
        assert!(undo.undo_stack().is_empty());
    }
}

#[test]
fn a_word_made_of_letters_of_two_stays_whole() {
    let doc = doc(1);
    let root = doc.get_or_insert_xml_fragment("test");
    let options = UndoOptions { keep_others: Some(&[]), ..Default::default() };
    let mut undo = UndoManager::<()>::with_options(options);
    undo.expand_scope(&doc, &root);
    undo.include_origin("claude");
    let text = {
        let mut txn = doc.transact_mut_with("claude");
        let block = root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        block.push_back(&mut txn, XmlTextPrelim::new("We meet on Tuesday at noon."))
    };
    {
        let mut txn = doc.transact_mut();
        text.remove_range(&mut txn, 12, 3);
        text.insert(&mut txn, 12, "hurs");
    }
    undo.undo_open(|_| true, |_| true, "", "note");
    assert_eq!(root.get_string(&doc.transact()), "<paragraph>Thursday</paragraph>");
}

#[test]
fn what_was_typed_into_a_proposal_goes_with_it() {
    let doc = doc(1);
    let text = doc.get_or_insert_text("test");
    let options = UndoOptions { keep_others: Some(&[]), ..Default::default() };
    let mut undo = UndoManager::<()>::with_options(options);
    undo.expand_scope(&doc, &text);
    undo.include_origin("claude");
    text.push(&mut doc.transact_mut(), "We need forty cakes.");
    let proposed = || Attrs::from([("new".into(), true.into())]);
    {
        let mut txn = doc.transact_mut_with("claude");
        text.format(&mut txn, 8, 5, Attrs::from([("old".into(), true.into())]));
        text.insert_with_attributes(&mut txn, 13, "fifty", proposed());
    }
    {
        let mut txn = doc.transact_mut();
        text.remove_range(&mut txn, 14, 4);
        text.insert_with_attributes(&mut txn, 14, "orty-five", proposed());
    }
    assert_eq!(undo.undo_open(|_| true, |_| false, "new", "note"), Some(true));
    assert_eq!(text.get_string(&doc.transact()), "We need forty cakes.");
}

#[test]
fn a_changed_word_that_someone_made_bold_stays_and_one_with_a_note_goes() {
    for (look, result) in [("bold", "On Tuesday, they say"), ("note", "On Monday, they say")] {
        let doc = doc(1);
        let text = doc.get_or_insert_text("test");
        let options = UndoOptions { keep_others: Some(&[]), ..Default::default() };
        let mut undo = UndoManager::<()>::with_options(options);
        undo.expand_scope(&doc, &text);
        undo.include_origin("claude");
        text.push(&mut doc.transact_mut(), "On Monday, they say");
        {
            let mut txn = doc.transact_mut_with("claude");
            text.remove_range(&mut txn, 3, 3);
            text.insert(&mut txn, 3, "Tues");
        }
        text.format(&mut doc.transact_mut(), 3, 7, Attrs::from([(look.into(), true.into())]));
        undo.undo_open(|_| true, |_| true, "", "note");
        assert_eq!(text.get_string(&doc.transact()), result);
    }
}
