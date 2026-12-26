# Publishing to YouTube

A saved clip or reel can go to the player's own YouTube channel. The player
connects the channel once, on Google's page in their browser, fills in one form
and presses Publish. Nothing is uploaded any other way.

The feature doesn't show in a build until that build is given a Google client id
and the address of the privacy policy.

## How a build gets them

From the environment, when it's compiled:

| Variable | |
|---|---|
| `VSHUB_YOUTUBE_CLIENT_ID` | the client id of the Google project |
| `VSHUB_YOUTUBE_CLIENT_SECRET` | the secret that comes with it |
| `VSHUB_PRIVACY_URL` | the privacy policy, an `https://` address |

They're not in this repository, and must not be:
[YouTube's developer policies](https://developers.google.com/youtube/terms/developer-policies)
forbid credentials in open source projects. For releases the first two are Actions
**secrets** and the address is an Actions **variable**; `release.yml` passes them on.

**The variable is the switch.** Until `VSHUB_PRIVACY_URL` is set, releases don't show
anything about YouTube, even with both secrets there. Set it when the policy is online
and the Google project is In production: while that's still in Testing, everyone who
isn't on its list is turned away. It takes effect in the next version that's built.

Google [says](https://developers.google.com/identity/protocols/oauth2/native-app)
a desktop app can't keep its secret, since it's inside the installed program.
What protects the sign-in is PKCE and the answer going to the player's own
computer. Anyone who builds the app from source needs their own Google project.

## Setting up the Google project

1. In the [Google Cloud console](https://console.cloud.google.com/), create a
   project only for VSHUB Clips and turn on **YouTube Data API v3**. YouTube wants
   exactly one project per app.
2. Under Google Auth Platform, fill in the name, support email, home page and
   privacy policy. Audience: **External**.
3. Data access: add only `https://www.googleapis.com/auth/youtube.upload`.
4. Clients: create one of the type **Desktop app**. That gives the id and secret.
5. Audience: add yourself as a test user.
6. Run `app/tools/youtube-trial.ps1`. It asks for the id and secret, keeps neither, and
   uploads your newest clip as private.

## Limits (checked 2026-12-25)

- **100 uploads a day** for everyone using the app together
  ([quota](https://developers.google.com/youtube/data/determine_quota_cost)). More needs
  [YouTube's audit](https://developers.google.com/youtube/data/guides/quota_and_compliance_audits).
- **While the project is in testing**, only up to 100 people on a list can connect, and
  [each connection ends after 7 days](https://support.google.com/cloud/answer/15549945).
- **In production but not verified**, people first see a warning that Google hasn't
  verified the app, and only
  [100 new users ever](https://support.google.com/cloud/answer/7454865) can connect. That
  number can't be reset.
- **[Verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification)**
  needs a home page and privacy policy on a domain proven to be yours in Search
  Console, a reason for the permission and a video of the sign-in and an upload.
  Google says up to 10 days.
- Since [November 2, 2026](https://developers.google.com/youtube/data/revision_history), uploads
  from projects YouTube hasn't audited may be public. They used to be locked to private.
  A video sent without a visibility becomes public, so the app always sends one.

## Privacy policy

In [privacy-policy.md](privacy-policy.md), and online as the VSHUB Clips section of
https://www.vshub.io/privacy, which is the address for `VSHUB_PRIVACY_URL`. When the app
starts sending or keeping something else, update both.

## Tried with Google

On December 26, 2026 `youtube-trial.ps1` signed in to a real channel and uploaded a clip as
private. The Publish window in an installed release hasn't been tried with Google yet.

## Trying it without Google

`devtest/youtube_server.py` stands in for Google and YouTube on your own computer. How to
build against it is at the top of that file. Such a build says that it's a test.
