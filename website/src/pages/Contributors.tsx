import { useEffect } from "react";

export const CONTRIBUTORS_TITLE = "Contributors | Quayside";
export const CONTRIBUTORS_DESCRIPTION = "Find the GitHub profiles of people who have contributed to Quayside.";

const contributors = [
  { name: "David Pine", login: "IEvangelist", avatarId: 7679720 },
  { name: "Pedro Brown", login: "pedrobrown", avatarId: 63321965 },
];

export function Contributors() {
  useEffect(() => {
    document.title = CONTRIBUTORS_TITLE;
  }, []);

  return (
    <main id="main" className="contributors-page">
      <h1>Contributors</h1>
      <ul className="contributor-roster" role="list">
        {contributors.map(({ name, login, avatarId }) => (
          <li key={login}>
            <a className="contributor-profile" href={`https://github.com/${login}`}>
              <img
                src={`https://avatars.githubusercontent.com/u/${avatarId}?s=128`}
                alt=""
                width={64}
                height={64}
                decoding="async"
                referrerPolicy="no-referrer"
              />
              <span>
                <strong>{name}</strong>
                <span className="contributor-handle">@{login}</span>
              </span>
            </a>
          </li>
        ))}
      </ul>
      <p className="contributor-assistance">
        <strong>AI assistance:</strong> Claude and Copilot.
      </p>
    </main>
  );
}
