import asyncio

# import time
# import uuid
import secrets

from fastapi import WebSocket, WebSocketDisconnect

from app.basic_auth import USERS

topic_subscribers: dict[str, dict[int, WebSocket]] = {}
_subscribers_lock = asyncio.Lock()


async def websocket_endpoint(websocket: WebSocket):
  await websocket.accept()
  topic = None
  username = None
  try:
    # --- Authenticate and Subscribe ---
    data = await websocket.receive_json()
    # timestamp = int(time.time())
    # uid = f"{timestamp}-{uuid.uuid4()}"
    username = data.get("username")
    password = data.get("password")
    topic = data.get("subscribe")

    if not username or not password or not topic:
      await websocket.send_json({"error": "Username, password, and topic required"})
      await websocket.close(code=1008)
      return

    expected_password = USERS.get(username)
    if not expected_password or not secrets.compare_digest(password, expected_password):
      await websocket.send_json({"error": "Invalid credentials"})
      await websocket.close(code=1008)
      return

    # Add websocket to topic subscribers
    async with _subscribers_lock:
      topic_subscribers.setdefault(topic, {})[id(websocket)] = websocket
    await websocket.send_json({"message": f"Subscribed to topic '{topic}' as {username}"})

    # --- Message Loop ---
    while True:
      msg_data = await websocket.receive_json()
      msg_topic = msg_data.get("topic")
      msg = msg_data.get("message")
      if not msg_topic or not msg:
        await websocket.send_json({"error": "Message and topic required"})
        continue

      # Broadcast to all subscribers of the topic
      async with _subscribers_lock:
        receivers = tuple(topic_subscribers.get(msg_topic, {}).values())

      if not receivers:
        continue

      results = await asyncio.gather(
        *(ws.send_json({"topic": msg_topic, "from": username, "message": msg}) for ws in receivers),
        return_exceptions=True,
      )

      # Remove dead connections (or failed sends)
      if any(isinstance(r, Exception) for r in results):
        async with _subscribers_lock:
          subscribers = topic_subscribers.get(msg_topic)
          if subscribers:
            for ws, r in zip(receivers, results, strict=False):
              if isinstance(r, Exception):
                subscribers.pop(id(ws), None)
            if not subscribers:
              topic_subscribers.pop(msg_topic, None)

  except WebSocketDisconnect:
    pass
  finally:
    # --- Clean Up ---
    if topic:
      async with _subscribers_lock:
        subscribers = topic_subscribers.get(topic)
        if subscribers:
          subscribers.pop(id(websocket), None)
          if not subscribers:
            topic_subscribers.pop(topic, None)
