import { describe, expect, it } from "vitest";
import { defaultPreferences, sanitizePreferences } from "../lib/preferences";
import preferencesFlight from "./fixtures/v0.13.1/preferences-flight-recorder.json";
import preferencesImageSuggestions from "./fixtures/v0.14.1/preferences-image-suggestions.json";

describe("the registry suggestions setting as it was saved", () => {
  it("keeps it off once turned off, starts earlier preferences with it on, and drops a value that isn't a switch", () => {
    expect(sanitizePreferences(preferencesImageSuggestions)).toEqual(preferencesImageSuggestions);
    expect({ ...defaultPreferences, ...sanitizePreferences(preferencesImageSuggestions) }.imageSuggestions).toBe(false);
    expect({ ...defaultPreferences, ...sanitizePreferences(preferencesFlight) }.imageSuggestions).toBe(true);
    expect(sanitizePreferences({ ...preferencesImageSuggestions, imageSuggestions: "off" })).not.toHaveProperty("imageSuggestions");
  });
});
