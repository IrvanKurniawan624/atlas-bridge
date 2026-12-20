# Try a local model

Run `python examples/demo.py local-llm` for a deterministic simulated response. The default path opens no network connection.

To try inference, start your own trusted chat-completions server on loopback port 11434 with a model already available. Replace `example-model` with its local model ID.

```bash
python examples/demo.py local-llm --model example-model
```

The example sends a synthetic greeting to `http://127.0.0.1:11434/v1/chat/completions` and expects a non-streaming JSON response with text at `choices[0].message.content`. It uses no API key. The connection timeout is 30 seconds. Choose a short response within the bridge's 8192-byte body limit.

If connection fails, check the listener, model ID and server API. A local proxy may still forward data to an external provider. Check the server configuration before using private inputs. For long-running inference, add [lease renewal](custom-workers.md) in the watcher.
