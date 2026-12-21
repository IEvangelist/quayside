import { useEffect } from "react";
import { Link } from "react-router";
import { ContainerArt } from "@app/components/art";

export function NotFound() {
  useEffect(() => {
    document.title = "Page not found · Quayside";
  }, []);
  return (
    <main id="main" className="not-found">
      <div className="not-found-art" aria-hidden="true">
        <ContainerArt />
      </div>
      <h1>Page not found</h1>
      <p>There's no page at this address. It may have moved when the docs were reorganized.</p>
      <p className="not-found-actions">
        <Link className="button button-primary" to="/">
          Back to the home page
        </Link>
        <Link className="button" to="/docs/introduction">
          Browse the docs
        </Link>
      </p>
    </main>
  );
}
