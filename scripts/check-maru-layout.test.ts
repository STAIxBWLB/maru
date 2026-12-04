import { describe, expect, it } from "vitest";
import { inspectMaruSource } from "./check-maru-layout.mjs";

const entries = {
  Workspace: new Set(["cache", "rules"]),
  Home: new Set(["settings.json", "runtime"]),
};

describe("Maru layout source guard", () => {
  it("refuses undeclared workspace paths in literals and joins", () => {
    const source = String.raw`
      fn paths(work: &Path) {
          work.join(".maru/mystery/a.json");
          work.join(r#".maru\unknown\item"#);
          let dir = work.join(".maru");
          dir.join("another");
          work.join(".maru").join("foreign");
      }
    `;
    expect(inspectMaruSource("src/work.rs", source, entries)).toEqual([
      expect.stringContaining("undeclared .maru entry mystery"),
      expect.stringContaining("undeclared .maru entry unknown"),
      expect.stringContaining("undeclared Workspace entry foreign"),
      expect.stringContaining("undeclared Workspace entry another"),
    ]);
  });

  it("checks home resolver calls and bound roots against home entries", () => {
    const source = `
      fn paths() {
          fs::maru_home()?.join("rules");
          let root = maru_home_dir()?;
          root.join("unknown");
          root.join("settings.json");
      }
    `;
    expect(inspectMaruSource("src/home.rs", source, entries)).toEqual([
      expect.stringContaining("undeclared Home entry rules"),
      expect.stringContaining("undeclared Home entry unknown"),
    ]);
  });

  it("recognizes a renamed home resolver import", () => {
    const source = `
      use crate::maru_dir::maru_home_dir as app_home;
      fn invalid() { app_home()?.join("cache"); }
    `;
    expect(inspectMaruSource("src/alias.rs", source, entries)).toEqual([
      expect.stringContaining("undeclared Home entry cache"),
    ]);
  });

  it("rejects a second home resolver even under another identifier", () => {
    const source = `
      fn another_app_home() -> PathBuf {
          let root = dirs::home_dir().unwrap();
          root.join(".maru")
      }
    `;
    expect(inspectMaruSource("src/other.rs", source, entries)).toEqual([
      expect.stringContaining("second .maru home resolver another_app_home"),
    ]);
  });

  it("omits comments and test-only code while checking production after it", () => {
    const source = `
      /* outer /* nested */ ".maru/comment" */
      #[cfg(test)]
      mod tests { fn path() { work.join(".maru/test-fixture"); } }
      #[cfg(test)]
      mod external_tests;
      fn paths() {
          // maru_home()?.join("comment");
          work.join(".maru/cache/build.json");
          maru_home_dir()?.join("runtime");
      }
    `;
    expect(inspectMaruSource("src/work.rs", source, entries)).toEqual([]);
  });
});
