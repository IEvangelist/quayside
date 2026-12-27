import { ArrowLeft, ArrowRight, Check, Clock, Link2, Rss } from "lucide-react";
import { useEffect, useRef, useState, type MouseEvent, type RefObject } from "react";
import { Link, useNavigate, useParams } from "react-router";
import { authors, formatDate, postBySlug, posts, usePost, type Post } from "../blog";
import { Comments } from "../components/Comments";
import { DiagramTools } from "../components/Diagrams";
import { useActiveHeading } from "../components/DocsLayout";
import { BASE, DownloadButton, Shot } from "../components/ui";
import { NotFound } from "./NotFound";

export const BLOG_TITLE = "Blog · Quayside";
export const BLOG_DESCRIPTION = "Posts from David Pine on building Quayside, a free desktop app for containers on WSL Containers, Docker Engine, Podman and Apple's containers.";

function Byline({ post, size = 40 }: { post: Post; size?: number }) {
  const author = authors[post.meta.author];
  return (
    <div className="byline">
      {author && <img className="avatar" src={`${BASE}${author.avatar}`} alt="" width={size} height={size} />}
      <div>
        <span className="byline-name">{post.meta.author}</span>
        <span className="byline-meta">
          <time dateTime={post.meta.date}>{formatDate(post.meta.date)}</time>
          <span aria-hidden="true">·</span>
          <span className="byline-time">
            <Clock size={13} aria-hidden="true" />
            {post.minutes} min read
          </span>
        </span>
      </div>
    </div>
  );
}

function Tags({ tags }: { tags: string[] }) {
  if (!tags.length) return null;
  return (
    <ul className="post-tags" aria-label="Topics">
      {tags.map((t) => (
        <li key={t}>{t}</li>
      ))}
    </ul>
  );
}

function FeaturedPost({ post }: { post: Post }) {
  return (
    <article className="post-feature">
      <div className="post-feature-copy">
        <h2>
          <Link to={`/blog/${post.slug}`} className="post-link">
            {post.meta.title}
          </Link>
        </h2>
        <p className="post-feature-desc">{post.meta.description}</p>
        <Tags tags={post.tags} />
        <Byline post={post} />
      </div>
      {post.meta.cover && (
        <div className="post-feature-art" aria-hidden="true">
          <Shot id={post.meta.cover} eager />
        </div>
      )}
    </article>
  );
}

export function BlogIndex() {
  useEffect(() => {
    document.title = BLOG_TITLE;
  }, []);
  const [latest, ...rest] = posts;
  return (
    <main id="main" className="blog" tabIndex={-1}>
      <header className="blog-head">
        <h1>The Quayside blog</h1>
        <p className="lede">Stories about building Quayside: why it exists, how each engine works under it, and what ships next.</p>
        <a className="text-link" href={`${BASE}blog/rss.xml`}>
          <Rss size={15} aria-hidden="true" />
          Follow with RSS
        </a>
      </header>
      {latest && <FeaturedPost post={latest} />}
      {rest.length > 0 && (
        <section className="post-list" aria-labelledby="older-posts">
          <h2 id="older-posts">Earlier posts</h2>
          <ol>
            {rest.map((p) => (
              <li key={p.slug} className="post-card">
                {p.meta.cover && (
                  <div className="post-card-art" aria-hidden="true">
                    <Shot id={p.meta.cover} />
                  </div>
                )}
                <div className="post-card-copy">
                  <span className="post-card-meta">
                    <time dateTime={p.meta.date}>{formatDate(p.meta.date)}</time>
                    <span aria-hidden="true">·</span>
                    <span>{p.minutes} min read</span>
                  </span>
                  <h3>
                    <Link to={`/blog/${p.slug}`} className="post-link">
                      {p.meta.title}
                    </Link>
                  </h3>
                  <p>{p.meta.description}</p>
                  <Tags tags={p.tags} />
                </div>
              </li>
            ))}
          </ol>
        </section>
      )}
    </main>
  );
}

/** A hairline under the header that fills as the reader moves through the article. */
function ReadingProgress({ target }: { target: RefObject<HTMLElement | null> }) {
  const bar = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let frame = 0;
    const update = () => {
      frame = 0;
      const el = target.current;
      if (!el || !bar.current) return;
      const box = el.getBoundingClientRect();
      const span = box.height - innerHeight;
      const done = span <= 0 ? 1 : Math.min(1, Math.max(0, -box.top / span));
      bar.current.style.transform = `scaleX(${done})`;
    };
    const schedule = () => (frame ||= requestAnimationFrame(update));
    addEventListener("scroll", schedule, { passive: true });
    addEventListener("resize", schedule);
    update();
    return () => {
      cancelAnimationFrame(frame);
      removeEventListener("scroll", schedule);
      removeEventListener("resize", schedule);
    };
  }, [target]);
  return <div className="reading-progress" ref={bar} aria-hidden="true" />;
}

function ShareRow({ post }: { post: Post }) {
  const url = () => (typeof location === "undefined" ? "" : location.href.split("#")[0]);
  const open = (href: (u: string) => string) => (e: MouseEvent) => {
    e.preventDefault();
    window.open(href(encodeURIComponent(url())), "_blank", "noopener,width=640,height=640");
  };
  const text = encodeURIComponent(post.meta.title);
  return (
    <div className="post-share" role="group" aria-label="Share this post">
      <CopyLink />
      <a className="button" data-size="sm" aria-label="Share on Bluesky" href="https://bsky.app/intent/compose" onClick={open((u) => `https://bsky.app/intent/compose?text=${text}%20${u}`)}>
        Bluesky
      </a>
      <a className="button" data-size="sm" aria-label="Share on LinkedIn" href="https://www.linkedin.com/sharing/share-offsite/" onClick={open((u) => `https://www.linkedin.com/sharing/share-offsite/?url=${u}`)}>
        LinkedIn
      </a>
      <a className="button" data-size="sm" aria-label="Share on X" href="https://x.com/intent/post" onClick={open((u) => `https://x.com/intent/post?text=${text}&url=${u}`)}>
        X
      </a>
    </div>
  );
}

function CopyLink() {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      className="button"
      data-size="sm"
      onClick={() => {
        void navigator.clipboard?.writeText(location.href.split("#")[0]).then(() => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1800);
        });
      }}
    >
      {copied ? <Check size={15} aria-hidden="true" /> : <Link2 size={15} aria-hidden="true" />}
      <span aria-live="polite">{copied ? "Copied" : "Copy link"}</span>
    </button>
  );
}

/** Same-site links inside the post navigate in the app instead of reloading the page. */
function useInternalLinks() {
  const navigate = useNavigate();
  return (e: MouseEvent<HTMLElement>) => {
    const a = (e.target as HTMLElement).closest("a");
    if (!a || e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey || a.target) return;
    const url = new URL(a.href, location.href);
    if (url.origin !== location.origin || !url.pathname.startsWith(BASE) || /\.\w+$/.test(url.pathname)) return;
    if (url.pathname === location.pathname && url.hash) return;
    e.preventDefault();
    navigate(`/${url.pathname.slice(BASE.length)}${url.hash}`);
  };
}

export function BlogPostPage() {
  const { slug = "" } = useParams();
  const post = postBySlug(slug);
  useEffect(() => {
    if (post) document.title = `${post.meta.title} · Quayside blog`;
  }, [post]);
  if (!post) return <NotFound />;
  return <BlogPost post={post} />;
}

/** The only hook here is use(), so suspending while the Markdown loads leaves the page's other hooks alone. */
function PostBody({ slug, onClick }: { slug: string; onClick: (e: MouseEvent<HTMLElement>) => void }) {
  const doc = usePost(slug)!;
  const prose = useRef<HTMLDivElement>(null);
  return (
    <>
      <div ref={prose} className="prose post-prose" onClick={onClick} dangerouslySetInnerHTML={{ __html: doc.html }} />
      <DiagramTools prose={prose} page={{ path: `blog/${slug}`, section: "Quayside blog" }} html={doc.html} />
    </>
  );
}

function Contents({ toc, active }: { toc: { id: string; text: string }[]; active: string | null }) {
  return (
    <ol>
      {toc.map((h) => (
        <li key={h.id}>
          <a href={`#${h.id}`} aria-current={active === h.id ? "location" : undefined}>
            {h.text}
          </a>
        </li>
      ))}
    </ol>
  );
}

function BlogPost({ post }: { post: Post }) {
  const article = useRef<HTMLElement>(null);
  const onClick = useInternalLinks();
  const toc = post.headings.filter((h) => h.depth === 2);
  const active = useActiveHeading(toc);
  const author = authors[post.meta.author];
  const index = posts.indexOf(post);
  const newer = index > 0 ? posts[index - 1] : null;
  const older = posts[index + 1] ?? null;

  return (
    <main id="main" className="post" tabIndex={-1}>
      <ReadingProgress target={article} />
      <article ref={article}>
        <header className="post-head">
          <Link to="/blog" className="post-back">
            <ArrowLeft size={15} aria-hidden="true" />
            All posts
          </Link>
          <h1>{post.meta.title}</h1>
          <p className="post-lede">{post.meta.description}</p>
          <div className="post-head-bar">
            <Byline post={post} size={44} />
            <CopyLink />
          </div>
        </header>
        {post.meta.cover && (
          <div className="post-cover">
            <Shot id={post.meta.cover} eager />
          </div>
        )}
        {toc.length > 1 && (
          <details className="post-contents">
            <summary>
              In this post <span>{toc.length} sections</span>
            </summary>
            <Contents toc={toc} active={null} />
          </details>
        )}
        <div className="post-body">
          {toc.length > 1 && (
            <nav className="post-toc" aria-labelledby="post-toc-title">
              <div>
                <h2 id="post-toc-title">In this post</h2>
                <Contents toc={toc} active={active} />
              </div>
            </nav>
          )}
          <PostBody slug={post.slug} onClick={onClick} />
        </div>
        <footer className="post-foot">
          <div className="post-foot-meta">
            {post.tags.length > 0 && (
              <div className="post-filed">
                <span>Filed under</span> <Tags tags={post.tags} />
              </div>
            )}
            <ShareRow post={post} />
          </div>
          {author && (
            <section className="author-card" aria-label="About the author">
              <img className="avatar" src={`${BASE}${author.avatar}`} alt="" width={64} height={64} />
              <div>
                <p className="author-card-name">{author.name}</p>
                <p>{author.bio}</p>
                <ul>
                  {author.links.map((l) => (
                    <li key={l.href}>
                      <a href={l.href} target="_blank" rel="noopener me">
                        {l.label}
                      </a>
                    </li>
                  ))}
                </ul>
              </div>
            </section>
          )}
          <section className="post-cta" aria-labelledby="post-cta-title">
            <h2 id="post-cta-title">Try Quayside</h2>
            <p>Free and open source, for Windows, with previews for macOS and Linux.</p>
            <div className="post-cta-actions">
              <DownloadButton menu />
              <Link className="button" to="/docs/introduction">
                Read the docs
              </Link>
            </div>
          </section>
          {(newer || older) && (
            <nav className="doc-pager" aria-label="More posts">
              {older ? (
                <Link to={`/blog/${older.slug}`} className="pager-link" rel="prev">
                  <span className="pager-dir">
                    <ArrowLeft size={14} aria-hidden="true" /> Older
                  </span>
                  <span className="pager-title">{older.meta.title}</span>
                </Link>
              ) : (
                <span />
              )}
              {newer && (
                <Link to={`/blog/${newer.slug}`} className="pager-link pager-next" rel="next">
                  <span className="pager-dir">
                    Newer <ArrowRight size={14} aria-hidden="true" />
                  </span>
                  <span className="pager-title">{newer.meta.title}</span>
                </Link>
              )}
            </nav>
          )}
          <Comments key={post.slug} slug={post.slug} />
        </footer>
      </article>
    </main>
  );
}
