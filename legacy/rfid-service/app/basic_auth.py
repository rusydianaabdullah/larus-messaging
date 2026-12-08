import os


def _load_users() -> dict[str, str]:
  """Credentials come from RFID_USERS ("user:pass,user2:pass2").

  Missing or malformed configuration is a startup error rather than a silent
  fallback -- subscribers authenticate against this, so failing at boot is
  far easier to diagnose than rejected connections appearing in the wild.
  """
  raw = os.environ.get("RFID_USERS", "").strip()
  if not raw:
    raise RuntimeError("RFID_USERS is not set. Expected \"user:pass,user2:pass2\". See .env.example.")

  users: dict[str, str] = {}
  for pair in raw.split(","):
    pair = pair.strip()
    if not pair:
      continue
    username, separator, password = pair.partition(":")
    if not separator or not username or not password:
      raise RuntimeError(f"Malformed RFID_USERS entry: {pair!r}. Expected \"user:pass\".")
    users[username] = password

  if not users:
    raise RuntimeError("RFID_USERS contained no usable credentials.")

  return users


USERS = _load_users()
