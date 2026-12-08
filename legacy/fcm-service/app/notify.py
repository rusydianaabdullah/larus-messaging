from typing import Literal

from firebase_admin import messaging
from pydantic import BaseModel, Field, model_validator

# Seconds FCM keeps trying before giving up. The default is four weeks, which is wrong for a
# wake-up bell: a phone that was off all afternoon does not want this morning's "New message"
# arriving now, long after the chat was read on another device. An hour is long enough to cover
# a tunnel or a flat battery and short enough that nothing stale ever surfaces.
WEBPUSH_TTL_SECONDS = 3600

# The same argument taken to its conclusion for a ring, where "stale" is measured in seconds
# rather than hours. This is roughly the life of the call offer it accompanies (see
# apk-general/family-group/plan.md, phase 8): past it the caller has given up, and a push that
# arrives later rings a phone about nothing.
CALL_TTL_SECONDS = 45

# The value stamped into `data` so a recipient can route a push without inferring what it is
# from which other fields happen to be present.
CALL_KIND = "call"
MESSAGE_KIND = "message"


class NotifyRequest(BaseModel):
  """Exactly one of token/topic selects the recipient(s).

  `kind` picks between the two things this service sends, and defaults to the one it has always
  sent so that no existing caller changes behaviour by upgrading past this field.

  - `message` -- a chat doorbell. Carries a real `notification` payload (not just `data`), which
    is what lets FCM show a system-tray notification automatically when the recipient app is
    backgrounded, and hand the message to app code (which can suppress it) when the app is in
    the foreground -- no server-side foreground tracking needed.

  - `call` -- an incoming call. Deliberately carries *no* `notification` payload, because that
    convenience is exactly what breaks a ring: when one is present and the Android app is
    backgrounded, the OS draws the notification itself and `onMessageReceived` never runs, so
    the app never gets the chance to play a ringtone, vibrate, or raise a full-screen
    incoming-call UI. Data-only is what makes the app's own code the thing that wakes up.

  Neither kind carries anything identifying. Title and body cross Google's servers in the clear
  and are shown verbatim, so the chat doorbell's are generic; a call push carries less still,
  and the caller's name is only ever learned by decrypting the MQTT offer on the device.
  """

  token: str | None = Field(default=None, description="Target a single device.")
  topic: str | None = Field(default=None, description="Target every device subscribed to this topic.")
  kind: Literal["message", "call"] = Field(
    default=MESSAGE_KIND,
    description="What this push is. Defaults to the chat doorbell, which is all this service used to send.",
  )
  title: str | None = Field(default=None, description="Required for kind=message; unused for kind=call.")
  body: str | None = Field(default=None, description="Required for kind=message; unused for kind=call.")
  data: dict[str, str] | None = Field(default=None, description="Optional extra key/value payload.")

  @model_validator(mode="after")
  def _exactly_one_target(self):
    if bool(self.token) == bool(self.topic):
      raise ValueError("Provide exactly one of \"token\" or \"topic\".")
    return self

  @model_validator(mode="after")
  def _title_and_body_when_rendered(self):
    """Required for a message, refused for a call.

    Not merely optional for a call: a caller that sends a title here is a caller that believes
    it will be displayed, and it will not be. Better to fail the request than to drop the field
    silently and let someone debug a notification that never shows the text they set.
    """
    if self.kind == CALL_KIND:
      if self.title is not None or self.body is not None:
        raise ValueError("\"title\" and \"body\" are not sent for kind=\"call\"; omit them.")
    elif not self.title or not self.body:
      raise ValueError("\"title\" and \"body\" are required for kind=\"message\".")
    return self

  @property
  def ttl_seconds(self) -> int:
    return CALL_TTL_SECONDS if self.kind == CALL_KIND else WEBPUSH_TTL_SECONDS

  def payload_data(self) -> dict[str, str]:
    """`data` with the kind stamped in, so the recipient does not have to guess.

    A copy, not a mutation of the request: the request object outlives this call in FastAPI's
    hands, and a validated model that quietly gains a field is a surprise waiting to happen.
    """
    return {**(self.data or {}), "kind": self.kind}


def _webpush_config(req: NotifyRequest) -> messaging.WebpushConfig:
  """Delivery options for browser recipients -- which on iOS means Apple's push service.

  Without an explicit `Urgency` a webpush message is sent at `normal`, and iOS treats normal
  urgency as "deliver when convenient": it will sit on it while the device is idle or in Low
  Power Mode, sometimes for long enough that the user has concluded push is broken. A wake-up
  bell for a live conversation is exactly what `high` is for. Android is unaffected either way
  -- it does not travel this path -- which is why the phone-to-phone case always looked fine.

  The notification block is a fallback, not the thing that renders: src/service-worker.ts owns
  the `push` event and composes its own notification from `data`. It matters only if a browser
  ever auto-displays before that handler runs -- which is precisely why a call omits it. A
  browser that auto-displayed "Family Group / New message" for an incoming call would be
  showing the wrong thing, and the service worker could not take it back.
  """
  headers = {"TTL": str(req.ttl_seconds), "Urgency": "high"}
  if req.kind == CALL_KIND:
    return messaging.WebpushConfig(headers=headers)
  return messaging.WebpushConfig(
    headers=headers,
    notification=messaging.WebpushNotification(
      title=req.title,
      body=req.body,
      icon="./icons/icon-192.png",
      tag=f"group:{req.data['groupId']}" if req.data and "groupId" in req.data else None,
    ),
  )


def send_notification(req: NotifyRequest) -> str:
  notification = (
    None
    if req.kind == CALL_KIND
    else messaging.Notification(title=req.title, body=req.body)
  )
  message = messaging.Message(
    notification=notification,
    data=req.payload_data(),
    token=req.token,
    topic=req.topic,
    webpush=_webpush_config(req),
    # Already high, and already the reason a wake-up gets out of Doze at all -- a call needs
    # nothing added here, only the shorter ttl.
    android=messaging.AndroidConfig(priority="high", ttl=req.ttl_seconds),
  )
  return messaging.send(message)
