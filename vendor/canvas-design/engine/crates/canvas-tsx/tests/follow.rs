use canvas_tsx::follow_ids;

fn follow(before: &str, after: &str) -> Vec<(String, String)> {
    let wrap = |jsx: &str| format!("export default () => {jsx};");
    follow_ids("a.tsx", &wrap(before), &wrap(after)).unwrap().into_iter().collect()
}

fn to(pairs: &[(String, String)], id: &str) -> Option<String> {
    pairs.iter().find(|(old, _)| old == id).map(|(_, new)| new.clone())
}

#[test]
fn an_element_is_found_after_others_came_before_it() {
    let ids = follow(
        "<R><B>Save</B><B>Cancel</B></R>",
        "<R gap={2}><B>New</B><Box><B>Save</B></Box><B quiet>Cancel</B></R>",
    );
    assert_eq!(to(&ids, "default/R").as_deref(), Some("default/R"));
    assert_eq!(to(&ids, "default/R/B").as_deref(), Some("default/R/Box/B"));
    assert_eq!(to(&ids, "default/R/B:2").as_deref(), Some("default/R/B:2"));
}

#[test]
fn a_pinned_id_is_followed_whatever_else_changed() {
    let ids =
        follow("<R><B data-dc-id=\"x\">a</B></R>", "<R><C><B data-dc-id=\"x\" big>b</B></C></R>");
    assert_eq!(to(&ids, "x").as_deref(), Some("x"));
}

#[test]
fn an_element_that_is_gone_or_unclear_is_left_out() {
    let ids = follow("<R><B>a</B><B>b</B><i /></R>", "<R><B>c</B></R>");
    assert_eq!(ids, [("default/R".to_string(), "default/R".to_string())]);
}

#[test]
fn a_retyped_element_that_is_the_only_one_is_still_itself() {
    let ids = follow("<R><h1>Old</h1><p>x</p></R>", "<R><p>x</p><h1>New words</h1></R>");
    assert_eq!(to(&ids, "default/R/h1").as_deref(), Some("default/R/h1"));
}

#[test]
fn the_same_file_maps_onto_itself() {
    let source = include_str!("fixtures/inbox.tsx");
    let ids = follow_ids("a.tsx", source, source).unwrap();
    assert_eq!(ids.len(), 19);
    assert!(ids.iter().all(|(old, new)| old == new), "{ids:?}");
}
