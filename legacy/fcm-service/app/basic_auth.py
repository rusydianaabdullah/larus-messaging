import os


def _load_users() -> dict[str, str]:
  """Credentials come from FCM_USERS ("user:pass,user2:pass2").

  Missing or malformed configuration is a startup error rather than a silent
  fallback -- callers authenticate against this, so failing at boot is far
  easier to diagnose than rejected requests appearing in the wild.
  """
  raw = os.environ.get("FCM_USERS", "").strip()
  if not raw:
    raise RuntimeError("FCM_USERS is not set. Expected \"user:pass,user2:pass2\". See .env.example.")

  users: dict[str, str] = {}
  for pair in raw.split(","):
    pair = pair.strip()
    if not pair:
      continue
    username, separator, password = pair.partition(":")
    if not separator or not username or not password:
      raise RuntimeError(f"Malformed FCM_USERS entry: {pair!r}. Expected \"user:pass\".")
    users[username] = password

  if not users:
    raise RuntimeError("FCM_USERS contained no usable credentials.")

  return users


USERS = _load_users()
