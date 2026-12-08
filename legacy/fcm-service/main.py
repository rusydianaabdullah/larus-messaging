from fastapi import Depends, FastAPI, HTTPException
from fastapi.middleware.cors import CORSMiddleware

from app.auth import require_basic_auth
from app.cors import allowed_origins
from app.firebase import init_firebase
from app.notify import NotifyRequest, send_notification
from app.subscribe import TopicRequest, TopicResponse, subscribe, unsubscribe

APP_TITLE = "fcm.larus.id"
app = FastAPI(title=APP_TITLE)

# Must come before the routes: the browser preflights every call the PWA makes here, and an
# unanswered preflight is indistinguishable from an outage on the client side. allow_credentials
# stays False on purpose -- this service authenticates with an explicit Authorization header,
# never a cookie, and False is what lets the allowlist stay a plain list of origins.
app.add_middleware(
  CORSMiddleware,
  allow_origins=allowed_origins(),
  allow_credentials=False,
  allow_methods=["GET", "POST", "OPTIONS"],
  allow_headers=["Authorization", "Content-Type"],
  max_age=86400,
)


@app.on_event("startup")
def _startup() -> None:
  init_firebase()


@app.post("/notify")
def notify(req: NotifyRequest, _user: str = Depends(require_basic_auth)) -> dict[str, str]:
  try:
    message_id = send_notification(req)
  except Exception as exc:
    raise HTTPException(status_code=502, detail=f"FCM send failed: {exc}")
  return {"message_id": message_id}


@app.post("/subscribe")
def subscribe_topic(req: TopicRequest, _user: str = Depends(require_basic_auth)) -> TopicResponse:
  try:
    return subscribe(req)
  except Exception as exc:
    raise HTTPException(status_code=502, detail=f"FCM subscribe failed: {exc}")


@app.post("/unsubscribe")
def unsubscribe_topic(req: TopicRequest, _user: str = Depends(require_basic_auth)) -> TopicResponse:
  try:
    return unsubscribe(req)
  except Exception as exc:
    raise HTTPException(status_code=502, detail=f"FCM unsubscribe failed: {exc}")


@app.get("/health")
def health() -> dict[str, str]:
  return {"status": "ok"}
