use serde_json::{Value as V, json};
use std::{
    env, fs,
    process::{Command, ExitCode},
};

type Result<T> = std::result::Result<T, String>;

fn gh(args: &[&str]) -> Result<V> {
    let out = Command::new("gh")
        .args(args)
        .output()
        .map_err(|e| format!("Cannot run gh: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().into());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}
fn rows(v: &V) -> Result<&[V]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or("Expected GitHub list".into())
}

fn changes(history: &[V], tags: &[V]) -> V {
    for (i, c) in history.iter().enumerate() {
        if let Some(tag) = tags.iter().find(|t| {
            let name = t["name"].as_str().unwrap_or("").trim_start_matches('v');
            t["commit"]["sha"] == c["sha"]
                && name.split('.').count() == 3
                && name.split('.').all(|n| n.parse::<u32>().is_ok())
        }) {
            return json!({"tag":tag["name"],"commits":i});
        }
    }
    V::Null
}

fn candidates(prs: &[V], base: &str, target: &str) -> Vec<V> {
    prs.iter()
        .filter(|p| {
            let title = p["title"].as_str().unwrap_or("").to_lowercase();
            p["baseRefName"] == base
                && !p["mergedAt"].is_null()
                && (title.starts_with("fix:")
                    || title.starts_with("fix(")
                    || title.starts_with("fix ")
                    || rows(&p["labels"])
                        .unwrap_or_default()
                        .iter()
                        .any(|l| l["name"] == "bug"))
                && !title.starts_with("fix(l10n)")
                && !title.starts_with("fix(deps")
                && !prs.iter().any(|b| {
                    b["baseRefName"] == target
                        && (b["state"] == "OPEN" || b["state"] == "MERGED")
                        && (b["headRefName"] == format!("backport/{}/{target}", p["number"])
                            || b["title"] == p["title"])
                })
        })
        .map(|p| json!({"title":p["title"],"url":p["url"]}))
        .collect()
}

fn failures(runs: &[V], sha: &V) -> Vec<V> {
    runs.iter()
        .filter(|r| {
            r["head_sha"] == *sha
                && matches!(
                    r["conclusion"].as_str(),
                    Some("failure" | "timed_out" | "action_required" | "startup_failure")
                )
        })
        .map(|r| json!({"name":r["name"],"url":r["html_url"]}))
        .collect()
}

fn scan(repo: &str, branches: &[&str]) -> Result<Vec<V>> {
    let api = |path: &str| gh(&["api", &format!("repos/{repo}/{path}")]);
    let tags = api("tags?per_page=100")?;
    let prs = gh(&[
        "pr",
        "list",
        "--repo",
        repo,
        "--state",
        "all",
        "--limit",
        "100",
        "--json",
        "number,title,url,baseRefName,headRefName,state,mergedAt,labels",
    ])?;
    let mut reports = vec![];
    for branch in branches {
        let history = api(&format!("commits?sha={branch}&per_page=100"))?;
        let commits = rows(&history)?;
        let sha = &commits.first().ok_or("No commits")?["sha"];
        let data = api(&format!(
            "actions/runs?branch={branch}&event=push&per_page=100"
        ))?;
        let runs = rows(&data["workflow_runs"])?;
        let fixes = if *branch == branches[0] {
            vec![]
        } else {
            candidates(rows(&prs)?, branches[0], branch)
        };
        reports.push(json!({"repository":repo,"branch":branch,"head":sha,"unreleased":changes(commits,rows(&tags)?),"runs":runs.iter().filter(|r|r["head_sha"]==*sha).count(),"failures":failures(runs,sha),"candidates":fixes}));
    }
    Ok(reports)
}

fn display(r: &V) {
    let c = &r["unreleased"];
    let release = if c.is_null() {
        "no recent release tag".into()
    } else {
        format!(
            "{} commits since {}",
            c["commits"],
            c["tag"].as_str().unwrap_or_default()
        )
    };
    println!(
        "{} @ {}   {release}   {} CI runs",
        r["repository"].as_str().unwrap(),
        r["branch"].as_str().unwrap(),
        r["runs"]
    );
    for (key, label, field) in [
        ("failures", "CI failed", "name"),
        ("candidates", "Check backport", "title"),
    ] {
        for item in r[key].as_array().unwrap() {
            println!(
                "  {label}  {}  {}",
                item[field].as_str().unwrap_or_default(),
                item["url"].as_str().unwrap_or_default()
            );
        }
    }
}

fn run() -> Result<bool> {
    let mut args = env::args().skip(1);
    let mut path = "apps.txt".to_string();
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => path = args.next().ok_or("Missing config path")?,
            "--json" => json = true,
            "--help" | "-h" => {
                println!("nc-maintenance [status] [--config apps.txt] [--json]");
                return Ok(true);
            }
            "status" => (),
            _ => return Err(format!("Unknown argument: {arg}")),
        }
    }
    let config = fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
    let mut reports = vec![];
    let mut errors = vec![];
    for line in config.lines() {
        let words: Vec<_> = line.split('#').next().unwrap().split_whitespace().collect();
        let Some((&repo, branches)) = words.split_first() else {
            continue;
        };
        if branches.is_empty()
            || repo.split('/').count() != 2
            || words.iter().any(|w| {
                w.starts_with('-')
                    || w.contains("..")
                    || !w
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
            })
        {
            return Err(format!("Invalid config: {line}"));
        }
        match scan(repo, branches) {
            Ok(items) => {
                if !json {
                    items.iter().for_each(display)
                }
                reports.extend(items)
            }
            Err(e) => {
                eprintln!("{repo}: {e}");
                errors.push(json!({"repository":repo,"error":e}))
            }
        }
    }
    if reports.is_empty() && errors.is_empty() {
        return Err("Empty config".into());
    }
    if json {
        println!("{}", json!({"reports":reports,"errors":errors}))
    }
    Ok(errors.is_empty())
}
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignores_prereleases_and_unrelated_tags() {
        let history = json!([{"sha":"head"},{"sha":"released"}]);
        let tags = json!([{"name":"v34.0.0","commit":{"sha":"other"}},{"name":"v10.1.1-rc1","commit":{"sha":"head"}},{"name":"v10.1.0","commit":{"sha":"released"}}]);
        assert_eq!(
            changes(rows(&history).unwrap(), rows(&tags).unwrap()),
            json!({"tag":"v10.1.0","commits":1})
        );
        assert!(changes(&[], &[]).is_null());
    }
    #[test]
    fn only_current_failures() {
        let runs = json!([{"head_sha":"old","conclusion":"failure"},{"head_sha":"new","conclusion":"success"},{"head_sha":"new","conclusion":"timed_out","name":"tests"}]);
        let failed = failures(rows(&runs).unwrap(), &json!("new"));
        assert_eq!(failed.len(), 1);
        assert_eq!(failed[0]["name"], "tests");
    }
    #[test]
    fn backports_are_branch_specific() {
        let mut prs = json!([{"number":42,"baseRefName":"main","title":"fix(ui): layout","mergedAt":"today"},{"baseRefName":"stable34","headRefName":"backport/42/stable34","state":"OPEN"}]);
        assert!(candidates(rows(&prs).unwrap(), "main", "stable34").is_empty());
        assert_eq!(candidates(rows(&prs).unwrap(), "main", "stable33").len(), 1);
        prs[1]["state"] = json!("CLOSED");
        assert_eq!(candidates(rows(&prs).unwrap(), "main", "stable34").len(), 1);
    }
}
