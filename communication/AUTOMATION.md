# Communication automation - decision record

**Status (2026-07): manual for now.** We generate drafts (via `/cross-post`) and a human posts them. This file records what we learned so that automating later is a decision to *execute*, not to re-research.

## Why manual first

Start simple, test the workflow by hand, feel where the pain actually is, then automate the painful parts with real knowledge of what the workflow needs. Nothing built now is wasted - the `brand/` layer and `/cross-post` packs feed any future automation directly.

## What can and can't be automated

Automatability is set by **each platform's own API**, not by the tool we pick. A scheduler can only publish where the platform exposes a publishing API.

| Platform         | Auto-postable? | Notes                                                                                                                                                                                                                                   |
| ---------------- | -------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Mastodon         | ✅ easy         | Token from Preferences -> Development. 2 API calls (upload media, create status). Token doesn't expire. No app review.                                                                                                                  |
| Bluesky          | ✅ easy         | App password. Session -> `uploadBlob` -> `createRecord`. Long-lived. No app review.                                                                                                                                                     |
| Website blog     | ✅ easy         | We write MDX in `website/blog/`; Cloudflare auto-deploys. Blog emits RSS/Atom (a cross-post source).                                                                                                                                    |
| Instagram        | ⚠️ heavy setup  | Needs our **own Meta Developer app** + an Instagram **Professional** account linked to a **Facebook Page** + `instagram_content_publish` (App Review). Media must be a **publicly-hosted JPEG URL** (no file upload). 25 posts/day cap. |
| LinkedIn         | ⚠️ heavy        | OAuth + Community Management API approval for company-page posting.                                                                                                                                                                     |
| YouTube          | ⚠️ heavy        | OAuth (Data API v3).                                                                                                                                                                                                                    |
| TikTok           | ⚠️ heavy        | Content Posting API needs an app audit (2-6 weeks); unaudited = private-only. Video only.                                                                                                                                               |
| X (Twitter)      | 💲 paid         | No free tier since Feb 2026; pay-per-use ~$0.015/plain post (needs a paid dev account).                                                                                                                                                 |
| **Patreon**      | ❌ impossible   | API **removed post-creation**; only read + webhooks. Use Patreon's **own in-dashboard scheduler**.                                                                                                                                      |
| **Steam**        | ❌ impossible   | Announcements are dashboard-only; the API is read/RSS-output only. (No page exists yet.)                                                                                                                                                |
| **Product Hunt** | ❌ manual       | One-off human launch.                                                                                                                                                                                                                   |

**Token expiry matters:** Mastodon + Bluesky tokens effectively don't expire (scripts need ~zero upkeep). IG / LinkedIn / YouTube / TikTok use OAuth2 tokens that expire and need refresh - that's the recurring operational pain a scheduler removes.

## Tool options (researched)

|                       | Postiz self-host | Postiz Cloud              | Mixpost self-host    | DIY scripts  |
| --------------------- | ---------------- | ------------------------- | -------------------- | ------------ |
| Cost                  | ~$5/mo VPS       | $39/mo (Team, for Benoît) | $269 one-time (Pro)  | free         |
| Claude access         | MCP + REST + CLI | same                      | MCP + API            | I build it   |
| UI for Benoît         | ✅                | ✅                         | ✅                    | ❌            |
| Channels              | 30+              | 30+                       | 12 (covers all ours) | per-platform |
| RSS blog->social auto | ✅                | ✅                         | partial              | ❌            |
| License               | AGPL-3.0         | SaaS                      | **MIT**              | our code     |
| Scheduling            | needs always-on  | always-on                 | needs always-on      | n/a          |

Key facts:
- **Both Postiz and Mixpost ship an MCP server** - Claude can post by tool call, *and* Benoît gets a normal Buffer-style composer + calendar UI (the AI/agent branding is optional; the manual scheduler is the core).
- **Scheduling of any kind requires an always-on server.** A server you only turn on to post can do immediate posts, but can't hold a queue or serve Benoît whenever he wants.
- No tool removes the Instagram Meta-app setup.

## When we feel the pain - recommended path

1. **First automation (cheap, high-value):** in-repo scripts for **Mastodon + Bluesky** only. Tokens don't expire, zero infra, fully version-controlled. Wire them into `/cross-post` so those two publish on approval. This likely removes most of the day-to-day friction.
2. **When Instagram auto-posting or Benoît's self-serve UI becomes worth it:** stand up **Postiz self-hosted on a ~$5/mo always-on VPS**. That unlocks, in one move: Benoît's manual composer + calendar, RSS blog->social auto-post, Claude MCP/API posting, and IG/LinkedIn/YouTube/TikTok (each needs its one-time OAuth/app setup - IG needs the Meta app). Add it as an MCP connector so Claude drives it directly.
3. **Mixpost** is the alternative to Postiz if we'd rather pay $269 once for an MIT-licensed, self-owned tool and accept slightly less momentum + fewer channels (still covers all of ours).

Patreon, Steam, and Product Hunt stay manual regardless - `/cross-post` always routes them to the manual tier.

## Deferred idea: show social posts on the website

The user floated embedding our social feed on the site. Deferred - Mastodon and Bluesky both offer embeddable timelines when we want it; nothing to build now.
