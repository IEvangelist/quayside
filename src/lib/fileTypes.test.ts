// i18n-ignore-file: a test, whose names and fixtures nobody reads in the app
import * as fc from "fast-check";
import { describe, expect, it } from "vitest";
import { fileType } from "./fileTypes";

describe("build filenames", () => {
  const classify = (name: string) => fileType({ name, isDir: false, kind: "file", mode: "-rw-r--r--" });

  it("recognizes Dockerfile variants", () => {
    expect(classify("Dockerfile.dev").lang).toBe("docker");
    expect(classify("api.dockerfile").lang).toBe("docker");
    expect(classify("Containerfile").lang).toBe("docker");
    expect(classify("container.dockerfile").label).toBe("Dockerfile");
    expect(classify("Containerfile.prod").label).toBe("Containerfile");
    expect(classify("api.dockerfile.txt").lang).not.toBe("docker");
  });

  it("uses the anchored build filename rather than another part of the name", () => {
    fc.assert(fc.property(
      fc.stringMatching(/^[a-z]{1,12}$/),
      fc.constantFrom(".", "_", "-"),
      (variant, separator) => {
        expect(classify(`Dockerfile${separator}container-${variant}`).label).toBe("Dockerfile");
        expect(classify(`container-${variant}.dockerfile`).label).toBe("Dockerfile");
        expect(classify(`${variant}.containerfile`).label).toBe("Containerfile");
        expect(classify(`${variant}.containerfile.txt`).lang).not.toBe("docker");
      },
    ));
  });
});
