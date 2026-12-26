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
forbid credentials in open source projects. For releases they belong in the
repository's Actions secrets, passed to the build step:

```yaml
env:
  VSHUB_YOUTUBE_CLIENT_ID: ${{ secrets.VSHUB_YOUTUBE_CLIENT_ID }}
  VSHUB_YOUTUBE_CLIENT_SECRET: ${{ secrets.VSHUB_YOUTUBE_CLIENT_SECRET }}
  VSHUB_PRIVACY_URL: ${{ vars.VSHUB_PRIVACY_URL }}
```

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
5. Add yourself as a test user and try it.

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

## What the privacy policy has to say

It has to be on the same domain as the home page. A draft for the YouTube part, to be
checked before it's published:

> VSHUB Clips uses YouTube API Services to upload videos to your YouTube channel when
> you ask it to. By using this feature you agree to the
> [YouTube Terms of Service](https://www.youtube.com/t/terms). Google's use of your data is
> described in the [Google Privacy Policy](https://policies.google.com/privacy).
>
> When you connect your channel, Google gives the app a key that lets it upload videos.
> The key is stored on your computer, in Windows Credential Manager. When you press
> Publish, the video, its title, its description and the settings you chose go from your
> computer straight to YouTube. YouTube answers with the video's address and your channel's
> name, which the app shows and forgets when it closes. It only remembers, on your
> computer, that you posted the video. None of this is sent to Versus Hub
> or anyone else.
>
> You can disconnect in the app's Settings, which deletes the key from your computer and
> cancels it at Google. You can also remove the access on
> [Google's security page](https://security.google.com/settings/security/permissions).
> Uninstalling the app doesn't delete the key, so disconnect first.
>
> Questions: (contact address)

## Trying it without Google

`devtest/youtube_server.py` stands in for Google and YouTube on your own computer. How to
build against it is at the top of that file. Such a build says that it's a test.
