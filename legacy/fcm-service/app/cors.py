import os

# The Android app talks to this service with HttpURLConnection, which has no same-origin policy
# and therefore never needed any of this. The PWA talks to it with fetch() from
# https://family-group.larus.id, a different origin, sending both an Authorization header and a
# JSON content type -- two things that force the browser to send a CORS preflight OPTIONS first.
# Without the middleware below FastAPI answers that preflight with 405 and no
# Access-Control-Allow-Origin, so the browser blocks the real request before it is ever sent:
# /notify never fires (a message from the browser wakes nobody) and /subscribe never lands (the
# browser's FCM token never joins its groups' topics, so nothing can wake the browser either).
DEFAULT_ORIGINS = (
  "https://family-group.larus.id",
  "http://localhost:5173",
  "http://localhost:4173",
)


def allowed_origins() -> list[str]:
  """Origins permitted to call this service from a browser.

  FCM_ALLOWED_ORIGINS overrides the defaults ("https://a.example,https://b.example").
  Deliberately an allowlist rather than "*": the credential is a shared one carried in an
  Authorization header, so there is no reason for an arbitrary page to be able to replay it.
  """
  raw = os.environ.get("FCM_ALLOWED_ORIGINS", "").strip()
  if not raw:
    return list(DEFAULT_ORIGINS)
  origins = [origin.strip().rstrip("/") for origin in raw.split(",")]
  return [origin for origin in origins if origin]
