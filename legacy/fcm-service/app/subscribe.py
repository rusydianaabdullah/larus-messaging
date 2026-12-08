from firebase_admin import messaging
from pydantic import BaseModel


class TopicRequest(BaseModel):
  """A web client cannot subscribe its own registration token to an FCM topic the way the
  Android SDK can on-device through Play services -- that call only exists server-side, via
  the Admin SDK used here. So a web client sends its token here once it has one, instead."""

  token: str
  topic: str


class TopicResponse(BaseModel):
  """`errors` is why a token was refused, not decoration.

  The Admin SDK reports a rejected token inside a 200 response with success_count 0 -- it does
  not raise -- so returning only the count turned "your token is dead, mint a new one" into
  silence, on both ends. A browser whose token has rotated gets that reason back now and can
  fetch a fresh one instead of retrying the same dead token forever.
  """

  success_count: int
  failure_count: int = 0
  errors: list[str] = []


def _result(response: messaging.TopicManagementResponse) -> TopicResponse:
  return TopicResponse(
    success_count=response.success_count,
    failure_count=response.failure_count,
    errors=[error.reason for error in response.errors],
  )


def subscribe(req: TopicRequest) -> TopicResponse:
  return _result(messaging.subscribe_to_topic([req.token], req.topic))


def unsubscribe(req: TopicRequest) -> TopicResponse:
  return _result(messaging.unsubscribe_from_topic([req.token], req.topic))
