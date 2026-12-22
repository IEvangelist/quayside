import { useEffect } from "react";
import roster from "../generated/contributors.json";

export const CONTRIBUTORS_TITLE = "Contributors | Quayside";
export const CONTRIBUTORS_DESCRIPTION = "Find the GitHub profiles of people who have contributed to Quayside.";

const avatarHost = "https://avatars.githubusercontent.com";

function ProfileList({ profiles }: { profiles: { name: string; href: string; avatar: string; handle?: string }[] }) {
  return (
    <ul className="contributor-roster" role="list">
      {profiles.map(({ name, href, avatar, handle }) => (
        <li key={href}>
          <a className="contributor-profile" href={href}>
            <img src={avatar} alt="" width={64} height={64} decoding="async" referrerPolicy="no-referrer" />
            <span>
              <strong className={handle ? undefined : "contributor-handle"}>{name}</strong>
              {handle && <span className="contributor-handle">{handle}</span>}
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
      <ProfileList profiles={roster.people.map(({ name, login, avatarId }) => ({
        name: name ?? `@${login}`,
        handle: name ? `@${login}` : undefined,
        href: `https://github.com/${login}`,
        avatar: `${avatarHost}/u/${avatarId}?s=128`,
      }))} />
      <section className="contributor-assistance" aria-labelledby="contributor-assistance-title">
        <h2 id="contributor-assistance-title">AI and automation</h2>
        <ProfileList profiles={roster.tools} />
      </section>
    </main>
  );
}
