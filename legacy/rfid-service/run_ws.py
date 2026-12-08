from fastapi import FastAPI

from app.websocket import websocket_endpoint

APP_TITLE = "ws.larus.id"
app = FastAPI(title=APP_TITLE)
app.websocket_route("/ws")(websocket_endpoint)
