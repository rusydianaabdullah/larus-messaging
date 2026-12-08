import secrets

from fastapi import Depends, HTTPException, status
from fastapi.security import HTTPBasic, HTTPBasicCredentials

from app.basic_auth import USERS

_security = HTTPBasic()


def require_basic_auth(credentials: HTTPBasicCredentials = Depends(_security)) -> str:
  """Validates HTTP Basic credentials against FCM_USERS, constant-time."""
  expected_password = USERS.get(credentials.username)
  password_matches = expected_password is not None and secrets.compare_digest(
    credentials.password, expected_password
  )
  # Compare against a dummy value even on unknown usernames, so a bad
  # username and a bad password take the same amount of time.
  if expected_password is None:
    secrets.compare_digest(credentials.password, "")

  if not password_matches:
    raise HTTPException(
      status_code=status.HTTP_401_UNAUTHORIZED,
      detail="Invalid credentials",
      headers={"WWW-Authenticate": "Basic"},
    )
  return credentials.username
