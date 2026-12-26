import { CircleDot, GitPullRequest } from "lucide-react";
import { useEffect } from "react";
import { REPO_URL } from "../data";
import roster from "../generated/contributors.json";

export const CONTRIBUTORS_TITLE = "Contributors | Quayside";
export const CONTRIBUTORS_DESCRIPTION = "Find the GitHub profiles of people who have contributed to Quayside.";

const avatarHost = "https://avatars.githubusercontent.com";

type Profile = { name: string; href: string; avatar: string; handle?: string; pullRequests: number; issues: number };

const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

function ProfileList({ profiles }: { profiles: Profile[] }) {
  return (
    <ul className="contributor-roster" role="list">
      {profiles.map(({ name, href, avatar, handle, pullRequests, issues }) => (
        <li key={href}>
          <a className="contributor-profile" href={href}>
            <img src={avatar} alt="" width={56} height={56} decoding="async" referrerPolicy="no-referrer" />
            <span className="contributor-who">
              <strong>{name}</strong>
              {handle && <span className="contributor-handle">{handle}</span>}
            </span>
            <span className="contributor-counts">
              {pullRequests > 0 && (
                <span>
                  <GitPullRequest size={14} aria-hidden="true" />
                  {count(pullRequests, "pull request")}
                </span>
              )}
              {issues > 0 && (
                <span>
                  <CircleDot size={14} aria-hidden="true" />
                  {count(issues, "issue")}
                </span>
              )}
            </span>
          </a>
        </li>
      ))}
    </ul>
  );
}

export function Contributors() {
  useEffect(() => {
    document.title = CONTRIBUTORS_TITLE;
  }, []);

  return (
    <main id="main" className="contributors-page">
      <h1>Contributors</h1>
      <p className="contributors-lede">
        Everyone who has opened an issue or pull request on <a href={REPO_URL}>Quayside's repository</a>, most active first.
      </p>
      <ProfileList profiles={roster.people.map(({ name, login, avatarId, pullRequests, issues }) => ({
        name: name ?? login,
        handle: `@${login}`,
        href: `https://github.com/${login}`,
        avatar: `${avatarHost}/u/${avatarId}?s=112`,
        pullRequests,
        issues,
      }))} />
      <section className="contributor-assistance" aria-labelledby="contributor-assistance-title">
        <h2 id="contributor-assistance-title">AI and automation</h2>
        <ProfileList profiles={roster.tools} />
      </section>
    </main>
  );
}
