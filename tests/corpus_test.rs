mod corpus;

use pdfleak::{Limits, check};

/// The feasibility gate asks for 8 of the 10 defects and no alarm on a clean control;
/// this test asks for all of them, with nothing extra reported.
#[test]
fn gate() {
    let mut found = 0;
    let mut problems = Vec::new();
    println!("| case | expected | reported | ok |\n|---|---|---|---|");
    for case in corpus::all() {
        let report = check(&case.bytes, &Limits::default());
        let reported: Vec<String> = report
            .findings()
            .map(|f| format!("{}: {}", f.kind.name(), f.text))
            .collect();
        let matched = case.expect.iter().all(|e| {
            report.findings().any(|f| {
                f.kind.name() == e.kind
                    && f.text.contains(e.contains)
                    && !f.text.contains(e.excludes)
            })
        });
        let ok =
            matched && report.findings().count() == case.expect.len() && report.gaps.is_empty();
        let wanted: Vec<_> = case.expect.iter().map(|e| e.contains).collect();
        println!(
            "| {} | {wanted:?} | {reported:?} {:?} | {ok} |",
            case.name, report.gaps
        );
        found += usize::from(ok && !case.expect.is_empty());
        if !ok {
            problems.push(case.name);
        }
    }
    println!("defects found exactly: {found}");
    assert!(problems.is_empty(), "failed: {problems:?}");
}
