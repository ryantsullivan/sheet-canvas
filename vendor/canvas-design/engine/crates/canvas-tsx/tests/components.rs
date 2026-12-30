use canvas_tsx::{Component, components};
use serde_json::json;

fn found(file: &str, source: &str) -> Vec<Component> {
    components(file, source).unwrap_or_else(|e| panic!("{e}"))
}

fn names(list: &[Component]) -> Vec<(Option<&str>, &str)> {
    list.iter().map(|c| (c.name.as_deref(), &*c.export)).collect()
}

fn props(component: &Component) -> Vec<&str> {
    component.props.iter().map(|p| &*p.name).collect()
}

#[test]
fn a_component_comes_with_its_props_and_what_is_said_of_it() {
    let list = found(
        "StatusBadge.tsx",
        r#"import type { HTMLAttributes } from 'react';

interface Base { id?: string }
interface Props extends Base {
  /** How the request stands. */
  status: 'open' | 'done';
  onPick?(id: string): void;
}

/**
 * Shows how a request stands.
 * Use it in lists.
 *
 * @example <StatusBadge status="open" />
 */
export function StatusBadge({ status }: Props) {
  return <span>{status}</span>;
}

export const Card = (props: Props & HTMLAttributes<HTMLElement>) => <div {...props} />;
export const LIMITS = { most: 5 };
export const useStatus = () => 1;
export function Sum() { return 2; }
function Hidden() { return <b />; }
"#,
    );
    assert_eq!(names(&list), [(Some("StatusBadge"), "StatusBadge"), (Some("Card"), "Card")]);
    assert_eq!(
        serde_json::to_value(&list[0]).unwrap(),
        json!({
            "name": "StatusBadge",
            "export": "StatusBadge",
            "line": 16,
            "about": "Shows how a request stands. Use it in lists.",
            "props": [
                { "name": "status", "type": "'open' | 'done'", "optional": false, "about": "How the request stands." },
                { "name": "onPick", "type": "function", "optional": true },
                { "name": "id", "type": "string", "optional": true },
            ],
            "more": false,
        })
    );
    assert_eq!(props(&list[1]), ["status", "onPick", "id"]);
    assert!(list[1].more);
}

#[test]
fn components_that_a_call_makes_are_found_too() {
    let list = found(
        "ui.tsx",
        r#"type FieldProps = { label: string };
const Field = React.forwardRef<HTMLInputElement, FieldProps>(function Field(props, ref) {
  return <input ref={ref} aria-label={props.label} />;
});
const Row: React.FC<React.PropsWithChildren<{ gap: number }>> = ({ children }) => <div>{children}</div>;
const Title = styled.h1`color: red;`;
const Big = styled(Title)({ fontSize: 40 });
export const Theme = createContext(null);
export { Field, Row as Line, Title, Big };
export default memo(Field);
"#,
    );
    let field = Some("Field");
    let expected = [
        (field, "Field"),
        (Some("Row"), "Line"),
        (Some("Title"), "Title"),
        (Some("Big"), "Big"),
        (field, "default"),
    ];
    assert_eq!(names(&list), expected);
    assert_eq!(props(&list[0]), ["label"]);
    assert_eq!(props(&list[4]), ["label"]);
    assert_eq!(props(&list[1]), ["gap", "children"]);
    assert!(list[2].more);
}

#[test]
fn whatever_can_be_used_as_a_tag_is_listed_once() {
    let list = found(
        "more.tsx",
        r#"import { Base } from './base';
interface A extends HTMLAttributes<HTMLElement> { tone: string }
interface B extends A { label: string }
export const H1 = (p: B) => <h1 />;
export function FAQ(p: A): Element;
export function FAQ(p: B): Element;
export function FAQ(p: any) { return <b /> }
const card = forwardRef((p: { a: 1 }, ref) => <b />);
export { card as Card, card as low };
export const Slim = memo(Base);
export const Later = dynamic(() => import('./x'));
export default function page({ 'aria-label': label, tone }) { return <b /> }
"#,
    );
    let exports: Vec<_> = list.iter().map(|c| &*c.export).collect();
    assert_eq!(exports, ["H1", "FAQ", "Card", "Slim", "Later", "default"]);
    assert_eq!(props(&list[0]), ["label", "tone"]);
    assert_eq!(props(&list[5]), ["aria-label", "tone"]);
    assert!(list[0].more && list[3].more && !list[5].more);
}

#[test]
fn a_file_without_types_says_what_it_takes_apart() {
    let list = found(
        "Pill.jsx",
        "export default function ({ tone = 'calm', label, ...rest }) {\n  return <i {...rest}>{label}{tone}</i>;\n}\n",
    );
    assert_eq!(names(&list), [(None, "default")]);
    let props: Vec<_> = list[0].props.iter().map(|p| (&*p.name, p.optional)).collect();
    assert_eq!(props, [("tone", true), ("label", false)]);
    assert!(list[0].more);
}

#[test]
fn types_that_go_round_in_circles_end() {
    let list = found(
        "a.tsx",
        "type A = B; type B = A;\nexport const X = (p: A) => <b />;\nexport const Y = Y;\n",
    );
    assert_eq!(names(&list), [(Some("X"), "X")]);
    assert!(list[0].more);
}
