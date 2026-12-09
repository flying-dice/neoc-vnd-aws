Feature: Bodies and replies of every size
  As an application that stores and reads large items
  I want large requests signed and large replies read whole
  So that size is never the reason a call fails

  Scenario Outline: A large request body is signed over every byte and delivered
    Given a loopback service answering 200 with {}
    When I request DynamoDB_20120810.PutItem of the service dynamodb with a body of <size> MB
    Then the request had a body of at least <size> MB, correctly signed

    Examples:
      | size |
      | 1    |
      | 8    |

  Scenario Outline: A large reply is read whole
    Given a loopback service whose 200 answer is a JSON document holding a string of <size> MB
    When I get a DynamoDB item with the body {}
    Then I get a reply with a string of <size> MB

    Examples:
      | size |
      | 1    |
      | 5    |
