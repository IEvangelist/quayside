import { describe, expect, it } from "vitest";
import { guessSnippetLang } from "../components/Snippet";

describe("guessSnippetLang", () => {
  it("recognizes the snippets Quayside generates", () => {
    expect(guessSnippetLang('{\n  "servers": {}\n}')).toBe("json");
    expect(guessSnippetLang("services:\n  web:\n    networks: [frontend, backend]")).toBe("yaml");
    expect(guessSnippetLang('New-Item -ItemType File -Force -Path "C:\\app\\notes.txt"')).toBe("powershell");
    expect(guessSnippetLang("resolver 127.0.0.11 valid=10s;\nset $up http://api:8080;")).toBe("nginx");
    expect(guessSnippetLang("Use api:8080 instead")).toBeUndefined();
  });
});
