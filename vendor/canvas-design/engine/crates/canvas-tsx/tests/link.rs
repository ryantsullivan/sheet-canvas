use canvas_tsx::{Linked, MAX_LINKED_BYTES, link};

fn linked(file: &str, source: &str) -> Linked {
    link(file, source).unwrap_or_else(|e| panic!("{e}"))
}

fn asks(linked: &Linked) -> Vec<(&str, usize)> {
    linked.requires.iter().map(|r| (&*r.from, r.line)).collect()
}

#[test]
fn a_component_of_an_app_becomes_the_body_of_a_function() {
    let out = linked(
        "src/StatusBadge.tsx",
        r#"import { useState } from 'react';
import type { Status } from './types';
import styles from './badge.module.css';
import * as all from '../all';

export interface Props { status: Status }
export function StatusBadge({ status }: Props) {
  const [on] = useState(true);
  return <span className={styles.badge} hidden={!on}>{all.name(status)}</span>;
}
export default StatusBadge;
"#,
    );
    let react = [("react/jsx-runtime", 1), ("react", 1), ("./badge.module.css", 3), ("../all", 4)];
    let mut found = asks(&out);
    found.sort_by_key(|(_, line)| *line);
    assert_eq!(found, react);
    assert!(out.code.contains("require(\"react/jsx-runtime\")"), "{}", out.code);
    assert!(out.code.contains("__esModule"));
    // Its helpers are in it, so it runs with nothing else.
    assert!(out.code.contains("function _interop_require_default("), "{}", out.code);
    for gone in ["import ", "export ", "@swc/helpers", "interface", "data-dc-id", "./types"] {
        assert!(!out.code.contains(gone), "{gone} is left in:\n{}", out.code);
    }
}

#[test]
fn the_name_of_a_file_says_how_to_read_it() {
    // An old cast, which is no JSX in a .ts file, and JSX in a .js file.
    assert!(link("a.ts", "export const a = <string>window.name;").is_ok());
    assert!(link("a.tsx", "export const a = <string>window.name;").is_err());
    assert!(link("a.js", "export const A = () => <b>hi</b>;").is_ok());
    let error = link("lib/a.js", "export const a: string = '';").unwrap_err();
    assert!(error.to_string().starts_with("lib/a.js:1:"), "{error}");
}

#[test]
fn a_package_that_uses_require_stays_as_it_is() {
    let out = linked(
        "node_modules/pill/index.js",
        r#"#!/usr/bin/env node
'use strict';
if (process.env.NODE_ENV === 'production') {
  module.exports = require('./pill.min.js');
} else {
  module.exports = require('./pill.dev.js');
}
var tone = process.env.NODE_ENV !== "production" ? require('./dev-tones') : null;
process.env.NODE_ENV !== 'production' && require('./warn');
try { require('optional-peer'); } catch (e) {}
function load(require) { return require('./not-this'); }
"#,
    );
    assert_eq!(asks(&out), [("./pill.min.js", 4), ("optional-peer", 10)]);
    assert!(out.requires[1].optional && !out.requires[0].optional);
    assert!(out.code.contains("module.exports = require("), "{}", out.code);
    assert!(!out.code.contains("NODE_ENV") && !out.code.contains("#!"));
}

#[test]
fn what_a_build_would_write_in_is_there() {
    let out = linked(
        "env.ts",
        "export const dev = import.meta.env.DEV;\nexport const url = import.meta.env.VITE_URL ?? '';\n",
    );
    assert!(!out.code.contains("import.meta"), "{}", out.code);
    // The name of something else is left alone.
    let own = linked(
        "own.js",
        "const process = { env: { NODE_ENV: 'x' } };\nexport default process.env.NODE_ENV;",
    );
    assert!(own.code.contains("process.env.NODE_ENV"), "{}", own.code);
}

#[test]
fn what_is_loaded_later_is_asked_for_too() {
    let out =
        linked("a.tsx", "export const later = () => import('./Chart');\nexport * from './rest';\n");
    let mut from: Vec<_> = asks(&out).into_iter().map(|(from, _)| from).collect();
    from.sort_unstable();
    assert_eq!(from, ["./Chart", "./rest"]);
}

#[test]
fn what_no_function_can_hold_is_refused_with_its_place() {
    let error = link("a.ts", "const a = 1;\nexport const b = await load(a);\n").unwrap_err();
    assert!(error.to_string().starts_with("a.ts:2:18: A design cannot use a file that waits"));
    assert!(link("a.ts", "export const b = async () => await load();").is_ok());
    // Also where it would never run, because the page could not read any of it.
    let mocks = "if (process.env.NODE_ENV !== 'production') { await import('./mocks'); }";
    assert!(link("a.ts", mocks).is_err());
    for sloppy in [
        "with (a) { b() }",
        "var a = 010;",
        "function f(a, a) {}",
        "var package = 4;",
        "delete a;",
        "@observer class A {}",
    ] {
        assert!(link("a.js", sloppy).is_err(), "{sloppy}");
    }
}

#[test]
fn code_that_nests_without_end_is_refused_and_long_chains_are_not() {
    assert!(link("a.js", &"(".repeat(1_000_000)).is_err());
    assert!(link("a.js", &format!("x = {}'';", "'a' + ".repeat(3000))).is_ok());
    assert!(link("a.js", &format!("{} b();", "if (a) { b() } else ".repeat(1500))).is_ok());
}

#[test]
fn a_file_may_use_the_names_of_the_function_it_becomes() {
    let out = linked("a.js", "const process = require('process');\nmodule.exports = process.x;");
    assert!(out.code.starts_with("{\n") && out.code.ends_with("\n}"), "{}", out.code);
}

#[test]
fn a_script_can_load_things_later_too() {
    let out = linked("a.js", "module.exports = () => import('./Chart');\nthis.x = require(`./b`);");
    assert_eq!(asks(&out), [("./Chart", 1), ("./b", 2)]);
    assert!(out.code.contains("this.x") && !out.code.contains("import("), "{}", out.code);
    assert!(!out.code.contains("__esModule\", {"), "{}", out.code);
    let caught = linked("a.ts", "export const a = async () => await import('opt').catch(() => 0);");
    assert!(caught.requires[0].optional);
}

#[test]
fn a_comment_can_choose_where_jsx_comes_from() {
    let out =
        linked("a.tsx", "/** @jsxImportSource @emotion/react */\nexport const A = () => <b />;");
    assert_eq!(asks(&out)[0].0, "@emotion/react/jsx-runtime");
}

#[test]
fn a_picture_beside_the_code_is_asked_for() {
    let source = "export const a = new URL('./logo.png', import.meta.url).href;\nif (import.meta.env.DEV) import('./mocks');";
    let out = linked("a.ts", source);
    assert_eq!(asks(&out), [("./logo.png", 1)]);
    assert!(out.code.contains("new URL(require('./logo.png').default)"), "{}", out.code);
}

#[test]
fn the_longest_file_is_named_as_too_long() {
    let error = link("big.js", &" ".repeat(MAX_LINKED_BYTES + 1)).unwrap_err();
    assert!(error.to_string().contains("larger than 2 MB"), "{error}");
}
