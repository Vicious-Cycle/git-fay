use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ATTR_START: &str = "# >>> git-fay managed block (do not edit manually)";
const ATTR_END: &str = "# <<< git-fay managed block";

const SUPPORTED_PATTERNS: &[&str] = &[
    "*.ts", "*.tsx", "*.js", "*.jsx", "*.mjs", "*.cjs", "*.py", "*.rs", "*.go", "*.json",
];

fn run_git(args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .with_context(|| format!("failed to execute git {}", args.join(" ")))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args.join(" "), stderr.trim());
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn repo_root() -> Result<PathBuf> {
    let root = run_git(&["rev-parse", "--show-toplevel"])
        .context("not inside a Git repository (run inside a repo or pass --global)")?;
    Ok(PathBuf::from(root))
}

fn managed_attributes_block() -> String {
    let mut lines = Vec::with_capacity(SUPPORTED_PATTERNS.len() + 2);
    lines.push(ATTR_START.to_string());
    for pat in SUPPORTED_PATTERNS {
        lines.push(format!("{pat} merge=fay"));
    }
    lines.push(ATTR_END.to_string());
    lines.join("\n")
}

fn strip_managed_block(content: &str) -> String {
    let mut result = Vec::new();
    let mut in_block = false;

    for line in content.lines() {
        if line.trim() == ATTR_START {
            in_block = true;
            continue;
        }
        if line.trim() == ATTR_END {
            in_block = false;
            continue;
        }
        if !in_block {
            result.push(line);
        }
    }

    let joined = result.join("\n");
    let trimmed = joined.trim_end();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

fn update_gitattributes(repo_dir: &Path, add: bool) -> Result<()> {
    let attr_path = repo_dir.join(".gitattributes");
    let existing = if attr_path.exists() {
        fs::read_to_string(&attr_path)
            .with_context(|| format!("failed to read {}", attr_path.display()))?
    } else {
        String::new()
    };

    let cleaned = strip_managed_block(&existing);

    if add {
        let block = managed_attributes_block();
        let next = if cleaned.is_empty() {
            format!("{block}\n")
        } else {
            format!("{cleaned}\n{block}\n")
        };
        fs::write(&attr_path, next)
            .with_context(|| format!("failed to write {}", attr_path.display()))?;
    } else if attr_path.exists() {
        if cleaned.is_empty() {
            fs::remove_file(&attr_path)
                .with_context(|| format!("failed to remove empty {}", attr_path.display()))?;
        } else {
            fs::write(&attr_path, cleaned)
                .with_context(|| format!("failed to write {}", attr_path.display()))?;
        }
    }

    Ok(())
}

pub fn init(global: bool) -> Result<()> {
    let scope_flag: Vec<&str> = if global { vec!["--global"] } else { vec![] };

    let mut name_args = vec!["config"];
    name_args.extend(&scope_flag);
    name_args.extend(["merge.fay.name", "fay semantic AST merge driver"]);
    run_git(&name_args)?;

    let mut driver_args = vec!["config"];
    driver_args.extend(&scope_flag);
    driver_args.extend(["merge.fay.driver", "git-fay merge-driver %O %A %B %L %P"]);
    run_git(&driver_args)?;

    if global {
        println!("Configured merge.fay globally in ~/.gitconfig.");
        println!("Note: add `*.ts merge=fay` (etc.) to a repo's .gitattributes, or run `fay init` inside a repo.");
    } else {
        let root = repo_root()?;
        update_gitattributes(&root, true)?;
        println!("Initialized git-fay in {}", root.display());
        println!("  - Registered merge.fay.driver in .git/config");
        println!("  - Updated .gitattributes for supported extensions");
    }

    Ok(())
}

pub fn uninstall(global: bool) -> Result<()> {
    let mut args = vec!["config"];
    if global {
        args.push("--global");
    }
    args.extend(["--remove-section", "merge.fay"]);
    // Ignore error if section does not exist
    let _ = run_git(&args);

    if !global {
        if let Ok(root) = repo_root() {
            update_gitattributes(&root, false)?;
            println!("Removed git-fay configuration from {}", root.display());
            return Ok(());
        }
    }

    println!("Removed git-fay configuration.");
    Ok(())
}

pub fn doctor() -> Result<bool> {
    let mut all_ok = true;

    match run_git(&["--version"]) {
        Ok(ver) => println!("[ok] {ver}"),
        Err(e) => {
            println!("[fail] git not found: {e}");
            all_ok = false;
        }
    }

    match run_git(&["config", "--get", "merge.fay.driver"]) {
        Ok(driver) => println!("[ok] merge.fay.driver = {driver}"),
        Err(_) => {
            println!("[warn] merge.fay.driver is not configured (run `fay init`)");
            all_ok = false;
        }
    }

    if let Ok(root) = repo_root() {
        let attr_path = root.join(".gitattributes");
        if attr_path.exists() {
            let content = fs::read_to_string(&attr_path).unwrap_or_default();
            if content.contains("merge=fay") {
                println!("[ok] .gitattributes contains merge=fay rules");
            } else {
                println!(
                    "[warn] .gitattributes exists but has no merge=fay rules (run `fay init`)"
                );
                all_ok = false;
            }
        } else {
            println!(
                "[warn] no .gitattributes found in {} (run `fay init`)",
                root.display()
            );
            all_ok = false;
        }
    } else {
        println!("[info] not inside a Git repository; skipped .gitattributes check");
    }

    Ok(all_ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_strip_managed_block_preserves_user_rules() {
        let input =
            format!("*.png binary\n\n{ATTR_START}\n*.ts merge=fay\n{ATTR_END}\n*.svg text\n");
        let stripped = strip_managed_block(&input);
        assert_eq!(stripped, "*.png binary\n\n*.svg text\n");
    }

    #[test]
    fn test_strip_managed_block_when_only_block_exists() {
        let input = format!("{ATTR_START}\n*.ts merge=fay\n{ATTR_END}\n");
        let stripped = strip_managed_block(&input);
        assert_eq!(stripped, "");
    }
}
