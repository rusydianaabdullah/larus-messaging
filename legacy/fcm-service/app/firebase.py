import os

import firebase_admin
from firebase_admin import credentials


def init_firebase() -> None:
  """Initializes the firebase-admin app from a mounted service-account key.

  GOOGLE_APPLICATION_CREDENTIALS must point at the JSON key file (see
  docker-compose.yml, which mounts it read-only). Failing at import time
  beats accepting requests that can never actually reach FCM.
  """
  if firebase_admin._apps:
    return

  key_path = os.environ.get("GOOGLE_APPLICATION_CREDENTIALS", "").strip()
  if not key_path:
    raise RuntimeError("GOOGLE_APPLICATION_CREDENTIALS is not set. See .env.example.")
  if not os.path.isfile(key_path):
    raise RuntimeError(f"GOOGLE_APPLICATION_CREDENTIALS points at a missing file: {key_path!r}.")

  firebase_admin.initialize_app(credentials.Certificate(key_path))
