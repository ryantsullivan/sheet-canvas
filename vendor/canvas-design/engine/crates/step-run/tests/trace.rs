//! Following one row, on a real DuckDB, which `node plugin/duckdb.mjs` fetches.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use step_plan::{Plan, Step};
use step_run::{DuckDb, Options, Runner, State, Trace, Where, Why};

const LONG: Duration = Duration::from_secs(60);

struct Place(PathBuf);

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Place {
    fn new(name: &str) -> Place {
        let at = std::env::temp_dir().join(format!("step-trace-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&at);
        fs::create_dir_all(at.join("project")).unwrap();
        let place = Place(at);
        place.write(
            "orders.csv",
            "id,member,shop,amount\n1,Ada,mill,5\n2,Bo,mill,7\n2,Bo,mill,7\n3,Cy,pier,-1\n4,Di,none,9\n5,Ada,pier,2\n",
        );
        place.write("shops.csv", "shop,town\nmill,Ely\npier,Hull\nlock,Ware\n");
        place
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.0.join("project").join(path), text).unwrap();
    }

    fn open(&self) -> Arc<Runner> {
        let duckdb = DuckDb::find().expect("Get DuckDB with: node plugin/duckdb.mjs");
        let (project, store) = (self.0.join("project"), self.0.join("store"));
        Runner::open(Options::new(&project, &store, &project.join("results"), duckdb)).unwrap()
    }
}

/// Steps that read two files, and then these: a name, what it needs, and its query.
fn flow(more: &[(&str, &[&str], &str)]) -> Plan {
    let step = |name: &str, needs: &[&str], reads: &[&str], sql: &str| Step {
        name: name.into(),
        sql: sql.into(),
        needs: needs.iter().map(|s| s.to_string()).collect(),
        reads: reads.iter().map(|s| s.to_string()).collect(),
        ..Step::default()
    };
    let mut steps = vec![
        step("orders", &[], &["orders.csv"], "from read_csv('orders.csv')"),
        step("shops", &[], &["shops.csv"], "select * from read_csv('shops.csv')"),
    ];
    steps.extend(more.iter().map(|(name, needs, sql)| step(name, needs, &[], sql)));
    Plan { version: 1, settings: vec![], steps }
}

fn trace(plan: &Plan, step: &str, row: u64) -> Trace {
    let place = Place::new(&format!("{step}-{row}-{:?}", std::thread::current().id()));
    place.open().trace(plan, step, row, LONG).unwrap()
}

/// `orders 1 2 (orders.csv 2 3)`, with `~` before the rows of a step that are not sure.
fn told(trace: &Trace) -> Vec<String> {
    let numbers = |all: Vec<u64>| all.iter().map(|n| format!(" {n}")).collect::<String>();
    let line = |step: &step_run::Followed| {
        let sure = if step.sure { "" } else { "~" };
        let rows = numbers(step.rows.iter().map(|row| row.row).collect());
        let mut line = format!("{sure}{}{rows}", step.step);
        for file in &step.files {
            line += &format!(" ({}{})", file.file, numbers(file.rows.clone()));
        }
        if let Some(left) = &step.left_out {
            line +=
                &format!(" ended: {:?} {}", left.why, left.condition.clone().unwrap_or_default());
        }
        if step.untraced.is_some() {
            line += " untraced";
        }
        line.trim().to_string()
    };
    trace.steps.iter().map(line).collect()
}

#[test]
fn from_a_total_to_the_files_and_back() {
    let plan = flow(&[
        ("good", &["orders"], "select * from orders\nwhere amount > 0 -- no returns"),
        (
            "named",
            &["good", "shops"],
            "select g.id, g.member, g.amount, s.town from good g join shops s using (shop)",
        ),
        (
            "towns",
            &["named"],
            "select town, sum(amount) as amount, count(*) as n from named group by town",
        ),
    ]);
    let ely = trace(&plan, "towns", 0);
    assert_eq!(ely.state, State::Ready);
    let town = ely.steps.last().unwrap();
    assert_eq!(town.place, Where::Here);
    let rows = if town.rows[0].values[0].as_deref() == Some("Ely") {
        ["orders 0 1 2 (orders.csv 1 2 3)", "shops 0 (shops.csv 1)", "good 0 1 2", "named 0 1 2"]
    } else {
        ["orders 5 (orders.csv 6)", "shops 1 (shops.csv 2)", "good 4", "named 3"]
    };
    assert_eq!(told(&ely)[..4], rows);
    // One of two equal rows is followed alone, until they are added up.
    let second = trace(&plan, "orders", 2);
    let told_second = told(&second);
    assert_eq!(told_second[..2], ["orders 2 (orders.csv 3)", "good 2"]);
    assert!(told_second[2].starts_with("named ") && second.steps[2].count == 1);
    assert_eq!(second.steps[3].count, 1);
    assert_eq!(second.steps[0].rows[0].values[1].as_deref(), Some("Bo"));
}

#[test]
fn says_where_a_row_ends() {
    let plan = flow(&[
        ("good", &["orders"], "select * from orders where amount > 0 -- no returns"),
        (
            "named",
            &["good", "shops"],
            "select g.*, town from good g join shops s on g.shop = s.shop",
        ),
        (
            "all_named",
            &["good", "shops"],
            "select g.*, town from good g left join shops s using (shop)",
        ),
        (
            "latest",
            &["all_named"],
            "select * from all_named qualify row_number() over (partition by member order by id desc) = 1",
        ),
    ]);
    let cy = trace(&plan, "orders", 3);
    assert_eq!(told(&cy), ["orders 3 (orders.csv 4)", "good ended: Filter amount > 0"]);
    let di = trace(&plan, "orders", 4);
    let di = (told(&di), di);
    assert_eq!(di.0[..3], ["orders 4 (orders.csv 5)", "good 3", "named ended: Join"]);
    assert_eq!(di.1.steps[3].count, 1);
    assert_eq!(di.1.steps[4].step, "latest");
    assert_eq!(di.1.steps[4].count, 1);
    // Ada's first order is not their latest.
    let ada = trace(&plan, "orders", 0);
    let ended = ada.steps.last().unwrap().left_out.clone().unwrap();
    assert_eq!(ended.why, Why::Filter);
    assert!(ended.condition.unwrap().starts_with("row_number()"));
    // No shop belongs to the row without one, and that is sure.
    let row = di.1.steps[3].rows[0].row;
    let back = trace(&plan, "all_named", row);
    let shops = back.steps.iter().find(|s| s.step == "shops").unwrap();
    assert_eq!((shops.count, shops.sure), (0, true));
}

#[test]
fn follows_other_kinds_of_steps() {
    let plan = flow(&[
        (
            "both",
            &["orders"],
            "select id, member from orders where shop = 'mill' union all by name select member, id, 1 as extra from orders where shop = 'pier'",
        ),
        ("once", &["orders"], "select distinct member, shop from orders"),
        (
            "with_name",
            &["orders"],
            "with m as (select * from orders where shop = 'mill') select id + 1 as next, upper(member) as who from m",
        ),
        (
            "inner_query",
            &["orders"],
            "select who from (select member as who, id from orders) where id = 3",
        ),
        (
            "long",
            &["orders"],
            "select * from (select id, amount, amount * 2 as twice from orders) unpivot (v for what in (amount, twice))",
        ),
        (
            "running",
            &["orders"],
            "select id, member, sum(amount) over (order by id rows unbounded preceding) as total from orders",
        ),
        (
            "sorted",
            &["orders"],
            "select * exclude (shop) replace (amount * 2 as amount) from orders order by amount desc limit 2",
        ),
        ("not_there", &["orders", "shops"], "select * from orders anti join shops using (shop)"),
        ("top", &["orders"], "select max(amount) as top from orders"),
    ]);
    let from = |step: &str, row: u64| {
        let trace = trace(&plan, step, row);
        let all = told(&trace);
        all.into_iter().find(|line| line.trim_start_matches('~').starts_with("orders")).unwrap()
    };
    assert_eq!(from("both", 3), "orders 3 (orders.csv 4)");
    assert_eq!(from("both", 2), "orders 2 (orders.csv 3)");
    assert_eq!(from("with_name", 0), "orders 0 (orders.csv 1)");
    assert_eq!(from("inner_query", 0), "orders 3 (orders.csv 4)");
    assert_eq!(from("long", 7), "orders 3 (orders.csv 4)");
    assert_eq!(from("sorted", 0), "orders 4 (orders.csv 5)");
    assert_eq!(from("not_there", 0), "orders 4 (orders.csv 5)");
    assert_eq!(from("top", 0), "orders 0 1 2 3 4 5 (orders.csv 1 2 3 4 5 6)");
    let bo = trace(&plan, "orders", 1);
    let count = |step: &str| bo.steps.iter().find(|s| s.step == step).map(|s| s.count);
    assert_eq!(count("once"), Some(1));
    assert_eq!(count("long"), Some(2));
    assert_eq!(count("running"), Some(1));
    let ended = bo.steps.iter().find(|s| s.step == "not_there").unwrap();
    assert_eq!(ended.left_out.as_ref().unwrap().why, Why::Join);
}

#[test]
fn says_what_it_cannot_follow() {
    let plan = flow(&[
        // Only the names of the columns tell here.
        ("wide", &["orders"], "pivot orders on shop using sum(amount) group by member"),
        (
            "nested",
            &["orders"],
            "select member, n from (select member, count(*) as n from orders group by member)",
        ),
        ("other", &["orders"], "select a.n * 2 as m from (select count(*) as n from orders) a"),
        ("broken", &["orders"], "select id::int, member::int as member from orders"),
    ]);
    let trace = trace(&plan, "orders", 0);
    assert_eq!(trace.state, State::Failed);
    assert_eq!(trace.error.as_ref().unwrap().step, "broken");
    let said = told(&trace);
    assert!(said[1].starts_with("~wide "), "{said:?}");
    assert!(said[2].starts_with("nested "), "{said:?}");
    assert_eq!(said[3], "other 0");
    assert_eq!(said[4], "~broken untraced");
}

#[test]
fn looks_into_queries_within_queries() {
    let plan = flow(&[
        (
            "share",
            &["orders", "shops"],
            "with t as (select shop, sum(amount) as total from orders group by shop) \
             select s.town, t.total from shops s left join t using (shop) order by town",
        ),
        (
            "levels",
            &["orders"],
            "select coalesce(shop, 'all') as shop, sum(amount) as total from orders \
             where shop <> 'none' group by rollup (shop) order by total desc",
        ),
        (
            "pairs",
            &["orders"],
            "select a.id, b.id as next from orders a join orders b on b.id = a.id + 1 where a.id = 3",
        ),
        (
            "names",
            &["orders", "shops"],
            "select count(*) as n from (select shop from orders union select shop from shops)",
        ),
        (
            "asked",
            &["orders", "shops"],
            "select id from orders where shop in (select shop from shops)",
        ),
    ]);
    // Ely, Hull, and Ware, whose shop has no orders.
    let share = |row| told(&trace(&plan, "share", row));
    assert_eq!(share(0)[..2], ["orders 0 1 2 (orders.csv 1 2 3)", "shops 0 (shops.csv 1)"]);
    assert_eq!(share(2)[..2], ["orders (orders.csv)", "shops 2 (shops.csv 3)"]);
    let level = trace(&plan, "levels", 0);
    assert_eq!(level.steps[1].rows[0].values[0].as_deref(), Some("all"));
    assert_eq!(told(&level)[0], "orders 0 1 2 3 5 (orders.csv 1 2 3 4 6)");
    assert_eq!(told(&trace(&plan, "pairs", 0))[0], "orders 3 4 (orders.csv 4 5)");
    let names = trace(&plan, "names", 0);
    assert_eq!((names.steps[0].count, names.steps[1].count), (6, 3));
    // A step that only a condition asks is not where a row comes from.
    let asked = trace(&plan, "asked", 0);
    assert_eq!(told(&asked), ["orders 0 (orders.csv 1)", "asked 0"]);
    let ware = told(&trace(&plan, "shops", 2));
    assert_eq!(ware, ["shops 2 (shops.csv 3)", "share 2", "names 0"]);
}

#[test]
fn a_row_that_is_not_there() {
    let place = Place::new("none");
    let (runner, plan) = (place.open(), flow(&[]));
    let error = runner.trace(&plan, "orders", 6, LONG).unwrap_err();
    assert_eq!(error.message, "This step has no such row any more.");
    assert_eq!(runner.trace(&plan, "nothing", 0, LONG).unwrap_err().step, "nothing");
}
